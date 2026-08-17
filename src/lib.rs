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
//! kernels come from `fgf` (`Gf8D`, polynomial `0x11D` — the RFC octet
//! field); mixed sparse/dense elimination and inactivation come from
//! `gfm::Hybrid`. The crate contains no `unsafe` code, no private field
//! loop, and no second Gaussian elimination.
//!
//! > FEC provides erasure protection only. It does not authenticate data:
//! > a corrupted or malicious encoding symbol contaminates the whole
//! > recovered object. Applications MUST verify integrity out of band.
//!
//! ## Layout
//! * [`Oti`] — the 12-octet Object Transmission Information.
//! * [`Geometry`] — source-block/sub-block partitioning and symbol
//!   addressing.
//! * [`SourceBlockEncoder`] / [`SourceBlockDecoder`] — the algebraic block
//!   codec over one source block.
//! * [`EncodingSymbolId`] and friends — the wire identifier newtypes.
//!
//! ## Feature flags
//!
//! * `std` (default) — enables `fgf`/`gfm` runtime CPU detection.
//! * `simd` (default, implies `std`) — runtime-dispatched SIMD kernels.
//! * `internals` — exposes the frozen RFC tables and unstable row streams
//!   for benchmarks. Nothing behind it is a compatibility promise.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]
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
mod block;
#[cfg(feature = "internals")]
pub mod constraints;
#[cfg(not(feature = "internals"))]
mod constraints;
mod object;

pub mod error;
pub mod id;
pub mod oti;
#[cfg(feature = "internals")]
pub mod parameters;
#[cfg(not(feature = "internals"))]
mod parameters;
pub mod partition;
#[cfg(feature = "internals")]
pub mod rand;
#[cfg(not(feature = "internals"))]
mod rand;
mod tables;
#[cfg(feature = "internals")]
pub mod tuple;
#[cfg(not(feature = "internals"))]
mod tuple;
pub mod wire;

#[cfg(feature = "internals")]
pub use tables::{DEGREE_THRESHOLDS, TABLE_2, V0, V1, V2, V3};

pub use block::{DecodeStatus, SourceBlockDecoder, SourceBlockEncoder};
pub use error::{DecodeError, EncodeError, ParameterError, WireError};
pub use id::{EncodingSymbolId, InternalSymbolId, SourceBlockNumber};
pub use object::{ObjectDecodeError, ObjectDecoder, ObjectEncodeError, ObjectEncoder};
pub use oti::{MAX_TRANSFER_LENGTH, OTI_LEN, Oti, OtiError};
pub use partition::Geometry;
pub use wire::{PAYLOAD_ID_LEN, Packet, PayloadId};
