//! Typed errors, one enum per caller-actionable domain.
//!
//! Rank deficiency is *not* an error: a decoder that cannot yet solve its
//! system is waiting for more symbols ([`crate::DecodeStatus`]), not
//! reporting a fault. Only malformed input, conflicting data, impossible
//! geometry, and inconsistent equation systems are errors.

use core::fmt;

/// Rejected wire input: truncated, reserved bits set, malformed packet
/// framing, or field out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WireError {
    /// The buffer is shorter than the fixed field or symbol payload it must
    /// carry.
    Truncated {
        /// Bytes the field needs.
        needed: usize,
        /// Bytes offered.
        got: usize,
    },
    /// The reserved OTI octet is not zero.
    ReservedNotZero {
        /// The offending octet.
        octet: u8,
    },
    /// A field exceeds its allowed range.
    FieldOutOfRange {
        /// Which field was rejected.
        field: &'static str,
        /// The rejected value.
        value: u64,
        /// The inclusive maximum.
        max: u64,
    },
    /// An encoding packet violates RFC 6330 §4.4.2 framing rules (such as
    /// mixing source and repair symbols or carrying an illegal short tail).
    MalformedPacket {
        /// Which framing rule failed.
        reason: &'static str,
    },
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Truncated { needed, got } => {
                write!(f, "wire field truncated: need {needed} octets, got {got}")
            }
            Self::ReservedNotZero { octet } => {
                write!(f, "reserved OTI octet is non-zero: {octet:#04x}")
            }
            Self::FieldOutOfRange { field, value, max } => {
                write!(f, "{field} {value} out of range, max {max}")
            }
            Self::MalformedPacket { reason } => write!(f, "malformed packet: {reason}"),
        }
    }
}

/// A transport parameter combination the scheme cannot express.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParameterError {
    /// `K` exceeds the largest supported `K'`.
    UnsupportedK {
        /// The requested source-symbol count.
        k: u32,
        /// The largest supported value (56 403).
        max: u32,
    },
    /// The object geometry violates an RFC 6330 requirement.
    InvalidGeometry {
        /// Which relation failed.
        reason: &'static str,
    },
    /// A checked arithmetic overflow on the sizing path.
    Overflow {
        /// Which computation overflowed.
        what: &'static str,
    },
    /// The derivation inputs are unusable (non-positive where positive is
    /// required, alignment exceeding symbol size, and the like).
    InvalidDerivation {
        /// Which input was rejected.
        reason: &'static str,
    },
}

impl fmt::Display for ParameterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::UnsupportedK { k, max } => write!(f, "K = {k} unsupported, max {max}"),
            Self::InvalidGeometry { reason } => write!(f, "invalid geometry: {reason}"),
            Self::Overflow { what } => write!(f, "overflow computing {what}"),
            Self::InvalidDerivation { reason } => write!(f, "invalid derivation input: {reason}"),
        }
    }
}

/// The encoder rejected a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncodeError {
    /// The output buffer is not exactly one symbol.
    WrongBufferSize {
        /// Bytes one symbol holds.
        expected: usize,
        /// Bytes offered.
        got: usize,
    },
    /// The encoding symbol ID is outside the 24-bit domain.
    InvalidEncodingSymbolId {
        /// The rejected value.
        value: u32,
        /// The inclusive maximum.
        max: u32,
    },
    /// The internal solve failed on a combination RFC 6330 guarantees
    /// solvable. This is an implementation defect, not user input.
    InternalInvariant,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::WrongBufferSize { expected, got } => {
                write!(f, "output buffer must be {expected} octets, got {got}")
            }
            Self::InvalidEncodingSymbolId { value, max } => {
                write!(f, "encoding symbol ID {value} out of range, max {max}")
            }
            Self::InternalInvariant => {
                write!(f, "internal solve failed on a guaranteed-solvable system")
            }
        }
    }
}

/// The decoder rejected a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    /// The symbol is not `T` octets.
    WrongSymbolSize {
        /// Bytes one symbol holds.
        expected: usize,
        /// Bytes offered.
        got: usize,
    },
    /// The encoding symbol ID is outside the 24-bit domain.
    InvalidEncodingSymbolId {
        /// The rejected value.
        value: u32,
        /// The inclusive maximum.
        max: u32,
    },
    /// This ESI was already received with different bytes. The decoder
    /// cannot authenticate either version; the conflict is the caller's to
    /// resolve.
    ConflictingSymbol {
        /// The conflicting encoding symbol ID.
        esi: u32,
    },
    /// The received system is algebraically inconsistent: no assignment
    /// satisfies every equation. Corrupted or malicious data, not a
    /// shortage of symbols.
    InconsistentSymbols,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::WrongSymbolSize { expected, got } => {
                write!(f, "symbol must be {expected} octets, got {got}")
            }
            Self::InvalidEncodingSymbolId { value, max } => {
                write!(f, "encoding symbol ID {value} out of range, max {max}")
            }
            Self::ConflictingSymbol { esi } => {
                write!(f, "conflicting duplicate data for ESI {esi}")
            }
            Self::InconsistentSymbols => {
                write!(f, "received symbols form an inconsistent system")
            }
        }
    }
}

impl core::error::Error for WireError {}
impl core::error::Error for ParameterError {}
impl core::error::Error for EncodeError {}
impl core::error::Error for DecodeError {}
