//! `Deg`, `Tuple[K',X]`, and the `Enc` support enumeration
//! (RFC 6330 §§5.3.5.2–5.3.5.4).
//!
//! The RFC's §5.3.3.2 writes `Tuple[K, X]` where every surrounding use
//! (§5.3.3.4.1, §5.3.5.4) is `Tuple[K', X]`; interoperable implementations
//! use `K'`. This crate locks that choice: tuples are derived from the
//! parameter row, never from a separate `K`.
//!
//! Tuple arithmetic is explicitly wrapping modulo `2^32` — `X*A` exceeds
//! `2^32` for 24-bit `X` — so debug and release builds agree.

use crate::parameters::Parameters;
use crate::rand::rand;
use crate::tables::DEGREE_THRESHOLDS;

/// The six-value source tuple of one ISI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuple {
    /// LT degree, `1..=30` capped at `W-2`.
    pub d: u32,
    /// LT stride, `1..=W-1`.
    pub a: u32,
    /// LT start, `0..=W-1`.
    pub b: u32,
    /// PI degree, `2` or `3`.
    pub d1: u32,
    /// PI stride, `1..=P1-1`.
    pub a1: u32,
    /// PI start, `0..=P1-1`.
    pub b1: u32,
}

/// `Deg[v]` = the `d` with `f[d-1] <= v < f[d]`, capped at `W-2`.
#[inline]
#[must_use]
pub fn deg(v: u32, w: u32) -> u32 {
    let d = DEGREE_THRESHOLDS.partition_point(|&f| f <= v) as u32;
    // Table 2 guarantees W >= 17, so the cap never underflows.
    d.min(w - 2)
}

/// `Tuple[K',X]` for the parameter row `params` and ISI `x`.
#[must_use]
pub fn tuple(params: &Parameters, x: u32) -> Tuple {
    // A = 53591 + J*997, forced odd; B = 10267*(J+1); y = (B + X*A) mod 2^32.
    let mut a = 53_591u32.wrapping_add(params.j.wrapping_mul(997));
    if a.is_multiple_of(2) {
        a += 1;
    }
    let b = 10_267u32.wrapping_mul(params.j.wrapping_add(1));
    let y = b.wrapping_add(x.wrapping_mul(a));
    let v = rand(y, 0, 1 << 20);
    let d = deg(v, params.w);
    Tuple {
        d,
        a: 1 + rand(y, 1, params.w - 1),
        b: rand(y, 2, params.w),
        d1: if d < 4 { 2 + rand(x, 3, 2) } else { 2 },
        a1: 1 + rand(x, 4, params.p1 - 1),
        b1: rand(x, 5, params.p1),
    }
}

/// The largest possible `Enc` support: LT degree at most 30 plus PI degree
/// at most 3.
const MAX_SUPPORT: usize = 33;

/// Emits the sorted, distinct intermediate-symbol indices selected by the
/// `Enc` generator (RFC 6330 §5.3.5.3) for tuple `t` into `scratch`, and
/// returns the written slice.
///
/// LT indices come from the `b, b+a, b+2a, ...` walk over `0..W`; PI
/// indices from the `b1, b1+a1, ...` walk over `W..W+P` via `P1` skipping.
/// `W` and `P1` are prime and both strides are non-zero, so the taps of
/// each walk are distinct, and the two ranges are disjoint; the sorted
/// support is therefore strictly ascending.
#[must_use]
pub fn enc_support<'a>(
    params: &Parameters,
    t: &Tuple,
    scratch: &'a mut [u32; MAX_SUPPORT],
) -> &'a [u32] {
    let mut len = 0;
    let mut b = t.b;
    scratch[len] = b;
    len += 1;
    for _ in 1..t.d {
        b = (b + t.a) % params.w;
        scratch[len] = b;
        len += 1;
    }
    let mut b1 = t.b1;
    while b1 >= params.p {
        b1 = (b1 + t.a1) % params.p1;
    }
    scratch[len] = params.w + b1;
    len += 1;
    for _ in 1..t.d1 {
        b1 = (b1 + t.a1) % params.p1;
        while b1 >= params.p {
            b1 = (b1 + t.a1) % params.p1;
        }
        scratch[len] = params.w + b1;
        len += 1;
    }
    let support = &mut scratch[..len];
    support.sort_unstable();
    debug_assert!(
        support.windows(2).all(|pair| pair[0] < pair[1]),
        "Enc support indices must be distinct"
    );
    support
}
