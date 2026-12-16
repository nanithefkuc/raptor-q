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
use alloc::vec::Vec;

use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::parameters::Parameters;

/// Builds the `S` LDPC row supports (sorted, distinct).
#[must_use]
pub fn row_supports(params: &Parameters) -> Vec<Vec<u32>> {
    let (s, b, w, p) = (params.s, params.b, params.w, params.p);
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(); s as usize];
    for i in 0..b {
        let a = 1 + i / s;
        let base = i % s;
        rows[base as usize].push(i);
        rows[((base + a) % s) as usize].push(i);
        rows[((base + 2 * a) % s) as usize].push(i);
    }
    for i in 0..s {
        let row = &mut rows[i as usize];
        row.push(w + i % p);
        row.push(w + (i + 1) % p);
        row.push(b + i);
        // One identity tap; the W-taps cannot coincide with any first-loop
        // tap (disjoint column ranges) but can coincide with each other.
    }
    for row in &mut rows {
        row.sort_unstable();
        cancel_even_runs(row);
    }
    rows
}

/// In-place XOR-fold: a value appearing an even number of times cancels.
fn cancel_even_runs(sorted: &mut Vec<u32>) {
    let mut write = 0;
    let mut read = 0;
    while read < sorted.len() {
        let value = sorted[read];
        let mut count = 1;
        while read + count < sorted.len() && sorted[read + count] == value {
            count += 1;
        }
        if count % 2 == 1 {
            sorted[write] = value;
            write += 1;
        }
        read += count;
    }
    sorted.truncate(write);
}

/// Streams the LDPC rows into `sink` with zero right-hand sides.
pub(crate) fn push_rows(
    params: &Parameters,
    sym_len: usize,
    sink: &mut Hybrid<RfcField>,
    zeros: &[u8],
) {
    debug_assert_eq!(zeros.len(), sym_len);
    for support in row_supports(params) {
        sink.push_binary_row(&support, zeros);
    }
}
