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

/// The RFC 6330 random number generator.
///
/// # Panics
///
/// Panics in debug builds if `m` is zero; production callers pass
/// validated positive moduli.
#[inline]
#[must_use]
pub fn rand(y: u32, i: u8, m: u32) -> u32 {
    debug_assert!(m > 0, "Rand modulus must be positive");
    let x0 = (y as u8).wrapping_add(i);
    let x1 = ((y >> 8) as u8).wrapping_add(i);
    let x2 = ((y >> 16) as u8).wrapping_add(i);
    let x3 = ((y >> 24) as u8).wrapping_add(i);
    (V0[x0 as usize] ^ V1[x1 as usize] ^ V2[x2 as usize] ^ V3[x3 as usize]) % m
}
