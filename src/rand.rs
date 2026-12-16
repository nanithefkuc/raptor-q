//! `Rand[y, i, m]` — RFC 6330 §5.3.5.1, verbatim.
//!
//! ```text
//! x0 = (y        + i) mod 2^8      Rand = (V0[x0] ^ V1[x1]
//! x1 = (y >> 8   + i) mod 2^8                 ^ V2[x2] ^ V3[x3]) mod m
//! x2 = (y >> 16  + i) mod 2^8
//! x3 = (y >> 24  + i) mod 2^8
//! ```
//!
//! The eight-bit additions wrap (`wrapping_add` on `u8`); the tables are
//! the frozen `V0`..`V3` tables of Section 5.5. `m` is validated
//! non-zero by every
//! caller before the `%` (the RFC defines `m` positive).

use crate::tables::{V0, V1, V2, V3};

/// Raw 32-bit `V0[x0] ^ V1[x1] ^ V2[x2] ^ V3[x3]` before modulo reduction.
#[inline]
#[must_use]
pub(crate) fn rand_raw(y: u32, i: u8) -> u32 {
    let x0 = (y as u8).wrapping_add(i);
    let x1 = ((y >> 8) as u8).wrapping_add(i);
    let x2 = ((y >> 16) as u8).wrapping_add(i);
    let x3 = ((y >> 24) as u8).wrapping_add(i);
    V0[x0 as usize] ^ V1[x1 as usize] ^ V2[x2 as usize] ^ V3[x3 as usize]
}

/// Precomputes the 64-bit Lemire fast-modulo reciprocal `ceil(2^64 / d)` for
/// `d >= 2`.
#[inline]
#[must_use]
pub(crate) const fn fastmod_recip(d: u32) -> u64 {
    debug_assert!(d >= 2, "fastmod divisor must be at least 2");
    u64::MAX / (d as u64) + 1
}

/// Exact `x % d` for any `x: u32` and `d >= 2` using precomputed
/// `recip = fastmod_recip(d)` (Lemire 2019).
#[inline]
#[must_use]
pub(crate) const fn fastmod_u32(x: u32, recip: u64, d: u32) -> u32 {
    let low = recip.wrapping_mul(x as u64);
    (((low as u128) * (d as u128)) >> 64) as u32
}

/// The RFC 6330 random number generator.
///
/// # Panics
///
/// Panics in debug builds if `m` is zero; production callers pass
/// validated positive moduli.
#[cfg(feature = "internals")]
#[inline]
#[must_use]
pub fn rand(y: u32, i: u8, m: u32) -> u32 {
    debug_assert!(m > 0, "Rand modulus must be positive");
    rand_raw(y, i) % m
}
