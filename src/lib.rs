//! # raptor-q
//!
//! A safe Rust implementation of the `RaptorQ` fully-specified FEC scheme for
//! object delivery, [RFC 6330](https://www.rfc-editor.org/rfc/rfc6330)
//! (FEC Encoding ID 6), including verified
//! [erratum 5548](https://www.rfc-editor.org/errata/eid5548) on the
//! transfer-length bound.
//!
//! `raptor-q` owns the RFC's frozen parameter tables, deterministic tuple
//! and constraint construction, object partitioning, wire identifiers, and
//! the encoder/decoder state machines. GF(256) arithmetic and byte-buffer
//! kernels come from `fgf` (`FiniteField<2, 8, Polynomial<RS>>`, polynomial
//! `0x11D` — the RFC octet field); mixed sparse/dense elimination and
//! inactivation come from `gfm::hybrid::Hybrid`. The crate contains no `unsafe`
//! code, no private field loop, and no second Gaussian elimination.
//!
//! > FEC provides erasure protection only. It does not authenticate data:
//! > a corrupted or malicious encoding symbol contaminates the whole
//! > recovered object. Applications MUST verify integrity out of band.
//!
//! ## Public Surface
//!
//! Every stable item has one canonical path at the crate root:
//!
//! * [`Oti`], [`FEC_ENCODING_ID`], [`OTI_LEN`], [`COMMON_OTI_LEN`],
//!   [`SCHEME_SPECIFIC_OTI_LEN`], [`MAX_TRANSFER_LENGTH`], [`OtiError`],
//!   [`derive_oti`] — the 12-octet Object Transmission Information (and split
//!   8+4 octet forms) plus §4.3 derivation.
//! * [`Geometry`] — source-block/sub-block partitioning and symbol addressing.
//! * [`PayloadId`], [`PAYLOAD_ID_LEN`], [`Packet`], [`PacketSymbols`] —
//!   4-octet FEC Payload IDs and multi-symbol packet views.
//! * [`EncodingSymbolId`], [`InternalSymbolId`], [`SourceBlockNumber`] —
//!   wire identifier newtypes and ESI/ISI translation.
//! * [`EncodingPlan`], [`SourceBlockEncoder`], [`SourceBlockDecoder`],
//!   [`DecodeStatus`] — the algebraic block codec over one source block.
//! * [`ObjectEncoder`], [`ObjectDecoder`], [`ObjectEncodeError`],
//!   [`ObjectDecodeError`] — object-delivery encoder and decoder.
//! * [`WireError`], [`ParameterError`], [`EncodeError`], [`DecodeError`] —
//!   typed error enums.
//!
//! ## Feature flags
//!
//! * `std` (default) — enables `fgf`/`gfm` runtime CPU detection.
//! * `simd` (default, implies `std`) — runtime-dispatched SIMD kernels.
//! * `simd512` (implies `simd`) — opt-in AVX-512 kernels through `fgf`/`gfm`.
//! * `internals` — visibility-only facade (`raptor_q::internals`) exposing the frozen
//!   RFC tables, tuple generators, and constraint row streams for benchmarks
//!   and experimentation. Nothing behind it is a compatibility promise.

#![cfg_attr(all(doctest, feature = "std"), doc = include_str!("../README.md"))]
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(missing_debug_implementations)]
#![warn(clippy::pedantic)]
// Wire fields arrive as usize-bounded values and are narrowed after
// validation at the type boundary; every narrowing below is checked or
// bounded by construction.
#![allow(clippy::cast_possible_truncation)]
// RFC 6330's formulas name their variables K, K', L, P, P1, S, H, W, B,
// U, A, B, d, a, b, d1, a1, b1; the code keeps those names on purpose.
#![allow(clippy::min_ident_chars)]
#![allow(clippy::many_single_char_names)]

extern crate alloc;

use fgf::binary::{Polynomial, RS};
use fgf::{Elem, FiniteField};

/// The RFC 6330 §5.7 octet field: GF(256) modulo `x^8 + x^4 + x^3 + x^2 + 1`
/// (`0x11D`), with primitive element `alpha = 2`.
pub(crate) type RfcField = FiniteField<2, 8, Polynomial<RS>>;

// RFC 6330 §5.7 pins alpha = 0x02; verify `fgf`'s generator agrees at compile time.
const _: () = assert!(Elem::<RfcField>::GENERATOR.to_raw() == 2);

mod block;
mod constraints;
mod error;
mod id;
mod object;
mod oti;
mod parameters;
mod partition;
mod rand;
mod tables;
mod tuple;
mod wire;

#[cfg(feature = "internals")]
pub mod internals;

pub use block::{DecodeStatus, EncodingPlan, SourceBlockDecoder, SourceBlockEncoder};
pub use error::{DecodeError, EncodeError, ParameterError, WireError};
pub use id::{EncodingSymbolId, InternalSymbolId, SourceBlockNumber};
pub use object::{ObjectDecodeError, ObjectDecoder, ObjectEncodeError, ObjectEncoder};
pub use oti::{
    COMMON_OTI_LEN, FEC_ENCODING_ID, MAX_TRANSFER_LENGTH, OTI_LEN, Oti, OtiError,
    SCHEME_SPECIFIC_OTI_LEN, derive_oti,
};
pub use partition::Geometry;
pub use wire::{PAYLOAD_ID_LEN, Packet, PacketSymbols, PayloadId};
