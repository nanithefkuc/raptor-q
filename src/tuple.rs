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
use crate::rand::{fastmod_u32, rand_raw};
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
    // 75.5% of uniform 20-bit draws resolve to d in 1..=4 (RFC 6330 Table 1).
    let d = if v < DEGREE_THRESHOLDS[2] {
        if v < DEGREE_THRESHOLDS[1] { 1 } else { 2 }
    } else if v < DEGREE_THRESHOLDS[4] {
        if v < DEGREE_THRESHOLDS[3] { 3 } else { 4 }
    } else {
        (4 + DEGREE_THRESHOLDS[4..].partition_point(|&f| f <= v)) as u32
    };
    // Table 2 guarantees W >= 17, so the cap never underflows.
    d.min(w - 2)
}

/// `Tuple[K',X]` for the parameter row `params` and ISI `x`.
#[inline]
#[must_use]
pub fn tuple(params: &Parameters, x: u32) -> Tuple {
    // y = (B + X*A) mod 2^32 with precomputed odd A and B on `params`.
    let y = params.tuple_b.wrapping_add(x.wrapping_mul(params.tuple_a));
    let v = rand_raw(y, 0) & ((1 << 20) - 1);
    let d = deg(v, params.w);
    Tuple {
        d,
        a: 1 + fastmod_u32(rand_raw(y, 1), params.recip_w_m1, params.w - 1),
        b: fastmod_u32(rand_raw(y, 2), params.recip_w, params.w),
        d1: if d < 4 { 2 + (rand_raw(x, 3) & 1) } else { 2 },
        a1: 1 + fastmod_u32(rand_raw(x, 4), params.recip_p1_m1, params.p1 - 1),
        b1: fastmod_u32(rand_raw(x, 5), params.recip_p1, params.p1),
    }
}

/// The largest possible `Enc` support: LT degree at most 30 plus PI degree
/// at most 3.
const MAX_SUPPORT: usize = 33;

/// Emits the distinct intermediate-symbol indices selected by the `Enc`
/// generator (RFC 6330 §5.3.5.3) into `scratch` without sorting, returning
/// the written slice (LT indices `0..t.d` in `0..W`, followed by PI indices
/// `t.d..t.d + t.d1` in `W..W+P`).
///
/// Suitable for commutative XOR folds (`SourceBlockEncoder::encode_into`,
/// missing-source regeneration, and post-completion verification).
#[inline]
#[must_use]
pub(crate) fn enc_support_unsorted<'a>(
    params: &Parameters,
    t: &Tuple,
    scratch: &'a mut [u32; MAX_SUPPORT],
) -> &'a mut [u32] {
    let w = params.w;
    let p = params.p;
    let p1 = params.p1;
    let a = t.a;
    let mut len = 0;
    let mut b = t.b;
    scratch[len] = b;
    len += 1;
    for _ in 1..t.d {
        b += a;
        if b >= w {
            b -= w;
        }
        scratch[len] = b;
        len += 1;
    }
    let a1 = t.a1;
    let mut b1 = t.b1;
    while b1 >= p {
        b1 += a1;
        if b1 >= p1 {
            b1 -= p1;
        }
    }
    scratch[len] = w + b1;
    len += 1;
    for _ in 1..t.d1 {
        b1 += a1;
        if b1 >= p1 {
            b1 -= p1;
        }
        while b1 >= p {
            b1 += a1;
            if b1 >= p1 {
                b1 -= p1;
            }
        }
        scratch[len] = w + b1;
        len += 1;
    }
    &mut scratch[..len]
}

/// Inline sort for small `u32` slices (`<= 30` elements, mostly length 2..=4).
#[inline]
fn sort_small_u32(slice: &mut [u32]) {
    match slice.len() {
        0 | 1 => {}
        2 => {
            if slice[0] > slice[1] {
                slice.swap(0, 1);
            }
        }
        3 => {
            if slice[0] > slice[1] {
                slice.swap(0, 1);
            }
            if slice[1] > slice[2] {
                slice.swap(1, 2);
            }
            if slice[0] > slice[1] {
                slice.swap(0, 1);
            }
        }
        _ => {
            for i in 1..slice.len() {
                let key = slice[i];
                let mut j = i;
                while j > 0 && slice[j - 1] > key {
                    slice[j] = slice[j - 1];
                    j -= 1;
                }
                slice[j] = key;
            }
        }
    }
}

/// Emits the sorted, distinct intermediate-symbol indices selected by the
/// `Enc` generator (RFC 6330 §5.3.5.3) for tuple `t` into `scratch`, and
/// returns the written slice.
///
/// LT indices come from the `b, b+a, b+2a, ...` walk over `0..W`; PI
/// indices from the `b1, b1+a1, ...` walk over `W..W+P` via `P1` skipping.
/// `W` and `P1` are prime and both strides are non-zero, so the taps of
/// each walk are distinct, and the two ranges are disjoint (`LT < W <= PI`);
/// sorting each half independently produces a strictly ascending support.
#[inline]
#[must_use]
pub fn enc_support<'a>(
    params: &Parameters,
    t: &Tuple,
    scratch: &'a mut [u32; MAX_SUPPORT],
) -> &'a [u32] {
    let support = enc_support_unsorted(params, t, scratch);
    let split = t.d as usize;
    let (lt, pi) = support.split_at_mut(split);
    sort_small_u32(lt);
    sort_small_u32(pi);
    debug_assert!(
        support.windows(2).all(|pair| pair[0] < pair[1]),
        "Enc support indices must be distinct"
    );
    support
}
