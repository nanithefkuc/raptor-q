//! The `S` LDPC rows of `A`: `G_LDPC,1 | I_S | G_LDPC,2`
//! (RFC 6330 §5.3.3.3, first relation set).
//!
//! The RFC writes the relation as accumulation loops over source columns;
//! each of the `S` constraint rows collects its taps column-major:
//! three taps per column `i < B` at rows `i%S`, `(i%S + a) % S`,
//! `(i%S + 2a) % S` with `a = 1 + i/S`; two taps per row `i < S` at
//! `W + i%P` and `W + (i+1)%P`; plus the identity column `B + i`.
//! Coincident taps cancel over GF(2), so each support is emitted sorted
//! and distinct.

use alloc::vec;
#[cfg(feature = "internals")]
use alloc::vec::Vec;

use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::parameters::Parameters;

/// Builds the `S` LDPC row supports (sorted, distinct) in a single pass
/// without sorting or post-hoc cancellation.
#[cfg(feature = "internals")]
#[must_use]
pub fn row_supports(params: &Parameters) -> Vec<Vec<u32>> {
    let (s, b, w, p) = (params.s, params.b, params.w, params.p);
    let cap = (3 * b.div_ceil(s) + 3) as usize;
    let mut rows: Vec<Vec<u32>> = (0..s).map(|_| Vec::with_capacity(cap)).collect();

    let mut base = 0u32;
    let mut a_mod = 1u32; // (1 + i / s) % s; s is prime >= 7 so 1 < s.
    for i in 0..b {
        let r0 = base;
        if a_mod == 0 {
            // Three coincident taps on `r0` fold to one over GF(2).
            rows[r0 as usize].push(i);
        } else {
            // `s` is an odd prime, so `a_mod != 0` guarantees `r0`, `r1`, `r2`
            // are pairwise distinct.
            let mut r1 = r0 + a_mod;
            if r1 >= s {
                r1 -= s;
            }
            let mut r2 = r1 + a_mod;
            if r2 >= s {
                r2 -= s;
            }
            rows[r0 as usize].push(i);
            rows[r1 as usize].push(i);
            rows[r2 as usize].push(i);
        }
        base += 1;
        if base == s {
            base = 0;
            a_mod += 1;
            if a_mod == s {
                a_mod = 0;
            }
        }
    }

    let mut r_mod = 0u32;
    for (r, row) in rows.iter_mut().enumerate() {
        // Identity column `b + r` lies in `[b, w)`, strictly above `< b`.
        row.push(b + r as u32);
        // PI taps `w + r % p` and `w + (r + 1) % p` lie in `[w, w + p)` and
        // are distinct since `p >= 10`.
        let next = if r_mod + 1 == p { 0 } else { r_mod + 1 };
        let (lo, hi) = if r_mod < next {
            (r_mod, next)
        } else {
            (next, r_mod)
        };
        row.push(w + lo);
        row.push(w + hi);
        r_mod = next;
        debug_assert!(
            row.windows(2).all(|pair| pair[0] < pair[1]),
            "LDPC support must be strictly ascending"
        );
    }
    rows
}

/// Streams the LDPC rows into `sink` with zero right-hand sides using one
/// flat backing buffer (avoiding `S` separate `Vec` allocations).
pub(crate) fn push_rows(
    params: &Parameters,
    sym_len: usize,
    sink: &mut Hybrid<RfcField>,
    zeros: &[u8],
) {
    debug_assert_eq!(zeros.len(), sym_len);
    let (s, b, w, p) = (params.s, params.b, params.w, params.p);
    let s_usize = s as usize;
    let stride = (3 * b.div_ceil(s) + 3) as usize;
    let mut buf = vec![0u32; s_usize * stride];
    let mut lens = vec![0usize; s_usize];

    let mut base = 0u32;
    let mut a_mod = 1u32;
    for i in 0..b {
        let r0 = base as usize;
        if a_mod == 0 {
            let pos = lens[r0];
            buf[r0 * stride + pos] = i;
            lens[r0] = pos + 1;
        } else {
            let mut r1 = base + a_mod;
            if r1 >= s {
                r1 -= s;
            }
            let mut r2 = r1 + a_mod;
            if r2 >= s {
                r2 -= s;
            }
            let r1 = r1 as usize;
            let r2 = r2 as usize;
            let p0 = lens[r0];
            buf[r0 * stride + p0] = i;
            lens[r0] = p0 + 1;
            let p1 = lens[r1];
            buf[r1 * stride + p1] = i;
            lens[r1] = p1 + 1;
            let p2 = lens[r2];
            buf[r2 * stride + p2] = i;
            lens[r2] = p2 + 1;
        }
        base += 1;
        if base == s {
            base = 0;
            a_mod += 1;
            if a_mod == s {
                a_mod = 0;
            }
        }
    }

    let mut r_mod = 0u32;
    for (r, &len) in lens.iter().enumerate() {
        let off = r * stride;
        let next = if r_mod + 1 == p { 0 } else { r_mod + 1 };
        let (lo, hi) = if r_mod < next {
            (r_mod, next)
        } else {
            (next, r_mod)
        };
        buf[off + len] = b + r as u32;
        buf[off + len + 1] = w + lo;
        buf[off + len + 2] = w + hi;
        let support = &buf[off..off + len + 3];
        debug_assert!(
            support.windows(2).all(|pair| pair[0] < pair[1]),
            "LDPC support must be strictly ascending"
        );
        sink.push_binary_row(support, zeros);
        r_mod = next;
    }
}
