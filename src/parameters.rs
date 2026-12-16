//! `K -> K'` lookup and the derived construction parameters
//! (RFC 6330 §5.3.3.3).
//!
//! Every supported `K'` comes from the frozen Table 2; `L, P, P1, U, B`
//! follow from the row with checked arithmetic. `P1` is computed, not
//! tabulated — the table carries no primes beyond `S` and `W`.

use crate::error::ParameterError;
use crate::rand::fastmod_recip;
use crate::tables::TABLE_2;

/// The largest supported `K'` (and therefore `K`).
pub const MAX_K_PRIME: u32 = 56_403;

/// The construction parameters of one extended source block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parameters {
    /// The extended source symbol count.
    pub k_prime: u32,
    /// The systematic index `J(K')`.
    pub j: u32,
    /// The number of LDPC symbols (rows).
    pub s: u32,
    /// The number of HDPC symbols (rows).
    pub h: u32,
    /// The number of LT symbols.
    pub w: u32,
    /// Total intermediate symbols, `K' + S + H`.
    pub l: u32,
    /// Permanently-inactive symbols, `L - W`.
    pub p: u32,
    /// The smallest prime at least `P`.
    pub p1: u32,
    /// Non-HDPC PI symbols, `P - H`.
    pub u: u32,
    /// LT symbols that are not LDPC symbols, `W - S`.
    pub b: u32,
    /// Precomputed odd multiplier `A = (53591 + J * 997) | 1` (wrapping) for `Tuple[K', X]`.
    pub(crate) tuple_a: u32,
    /// Precomputed offset `B = 10267 * (J + 1)` (wrapping) for `Tuple[K', X]`.
    pub(crate) tuple_b: u32,
    /// Lemire fastmod reciprocals for `W`, `W - 1`, `P1`, `P1 - 1`, `H`, `H - 1`.
    pub(crate) recip_w: u64,
    pub(crate) recip_w_m1: u64,
    pub(crate) recip_p1: u64,
    pub(crate) recip_p1_m1: u64,
    pub(crate) recip_h: u64,
    pub(crate) recip_h_m1: u64,
}

impl Parameters {
    /// The parameters of the smallest supported `K' >= k`.
    ///
    /// # Errors
    ///
    /// [`ParameterError::UnsupportedK`] if `k > 56_403` or `k` is zero.
    pub fn for_k(k: u32) -> Result<Self, ParameterError> {
        if k == 0 || k > MAX_K_PRIME {
            return Err(ParameterError::UnsupportedK {
                k,
                max: MAX_K_PRIME,
            });
        }
        // Table 2 K' column is strictly ascending; first row >= k.
        let row = TABLE_2
            .partition_point(|row| row[0] < k)
            .min(TABLE_2.len() - 1);
        Self::from_row(row)
    }

    /// The parameters of the exact table row `index`.
    fn from_row(index: usize) -> Result<Self, ParameterError> {
        let [k_prime, j, s, h, w] = TABLE_2[index];
        let l = k_prime
            .checked_add(s)
            .and_then(|v| v.checked_add(h))
            .ok_or(ParameterError::Overflow { what: "L" })?;
        let p = l.checked_sub(w).ok_or(ParameterError::InvalidGeometry {
            reason: "W > K' + S + H",
        })?;
        let p1 = smallest_prime_at_least(p);
        let mut tuple_a = 53_591u32.wrapping_add(j.wrapping_mul(997));
        if tuple_a.is_multiple_of(2) {
            tuple_a = tuple_a.wrapping_add(1);
        }
        let tuple_b = 10_267u32.wrapping_mul(j.wrapping_add(1));
        Ok(Self {
            k_prime,
            j,
            s,
            h,
            w,
            l,
            p,
            p1,
            u: p - h,
            b: w - s,
            tuple_a,
            tuple_b,
            recip_w: fastmod_recip(w),
            recip_w_m1: fastmod_recip(w - 1),
            recip_p1: fastmod_recip(p1),
            recip_p1_m1: fastmod_recip(p1 - 1),
            recip_h: fastmod_recip(h),
            recip_h_m1: fastmod_recip(h - 1),
        })
    }

    /// The parameters of the largest supported `K' <= bound`, if any.
    pub(crate) fn largest_k_prime_at_most(bound: u32) -> Option<u32> {
        let index = TABLE_2.partition_point(|row| row[0] <= bound);
        index.checked_sub(1).map(|i| TABLE_2[i][0])
    }
}

/// The smallest prime at least `x` (`x >= 2` always holds for `RaptorQ`
/// parameters; `0` and `1` map to `2` to keep the loop total).
#[must_use]
pub fn smallest_prime_at_least(x: u32) -> u32 {
    let mut candidate = x.max(2);
    while !is_prime(candidate) {
        candidate += 1;
    }
    candidate
}

/// Deterministic trial division; the values it sees are below `2^17`.
#[must_use]
pub fn is_prime(x: u32) -> bool {
    if x < 2 {
        return false;
    }
    if x.is_multiple_of(2) {
        return x == 2;
    }
    let mut d = 3u32;
    while d.saturating_mul(d) <= x {
        if x.is_multiple_of(d) {
            return false;
        }
        d += 2;
    }
    true
}
