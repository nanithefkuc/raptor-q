//! The `H` HDPC rows of `A`: `G_HDPC | I_H` with `G_HDPC = MT * GAMMA`
//! (RFC 6330 §5.3.3.3, second relation set).
//!
//! Neither factor is materialized. Column `j` of the product satisfies
//! `G[:,j] = MT[:,j] + alpha * G[:,j+1]` (GAMMA's columns step by alpha),
//! so the H coefficient registers walk right-to-left over `0..K'+S`,
//! multiply by alpha each step, and XOR in MT's two unit impulses
//! (`Rand[j+1,6,H]` and `Rand[j+1,6,H] + Rand[j+1,7,H-1] + 1 mod H`,
//! provably distinct rows); the final column is MT's `alpha^i` vector.
//! Each row then appends its identity column `K'+S + i`.
//! Exponentiation by alpha stays in the field element — periodic mod 255,
//! no integer powers.

use alloc::vec;
use alloc::vec::Vec;

use fgf::Elem;
use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::parameters::Parameters;
use crate::rand::rand;

/// Generates the `H` HDPC rows as sorted `(column, coefficient)` lists.
#[must_use]
pub fn rows(params: &Parameters) -> Vec<Vec<(u32, Elem<RfcField>)>> {
    let h = params.h as usize;
    let kp_s = params.k_prime + params.s;
    let alpha = Elem::<RfcField>::GENERATOR;

    // Per-row (column, coefficient) pairs, built column-major. Each row
    // holds at most one entry per column plus its identity tap, so the
    // exact capacity is known up front: no growth, no reallocation.
    let mut rows: Vec<Vec<(u32, Elem<RfcField>)>> = vec![Vec::with_capacity(kp_s as usize + 1); h];
    // Identity tap first: the walk below emits descending columns after
    // it, so one final reversal yields ascending order with the identity
    // column — larger than every walked column — back in last position.
    for (i, row) in rows.iter_mut().enumerate() {
        row.push((kp_s + i as u32, Elem::ONE));
    }
    let mut col = [Elem::<RfcField>::ZERO; 16];
    for (i, slot) in col.iter_mut().enumerate().take(h) {
        *slot = alpha.pow(i as u128);
        rows[i].push((kp_s - 1, *slot));
    }
    for j in (0..kp_s - 1).rev() {
        for coefficient in &mut col[..h] {
            *coefficient = coefficient.mul(alpha);
        }
        let r1 = rand(j + 1, 6, params.h);
        let r2 = (r1 + rand(j + 1, 7, params.h - 1) + 1) % params.h;
        col[r1 as usize] = col[r1 as usize].add(Elem::ONE);
        col[r2 as usize] = col[r2 as usize].add(Elem::ONE);
        for (i, &coefficient) in col[..h].iter().enumerate() {
            if !coefficient.is_zero() {
                rows[i].push((j, coefficient));
            }
        }
    }
    for row in &mut rows {
        row.reverse();
        debug_assert!(
            row.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "HDPC support must be distinct"
        );
    }
    rows
}

/// Streams the HDPC rows into `sink` with zero right-hand sides, as
/// **deferred** equations: dense rows excluded from sparse-phase
/// scheduling and released into the dense phase with their pivoted
/// columns substituted out in one pass. The answer is identical to the
/// eager push (proven by the frozen differentials); the schedule is not
/// quadratic in `L`.
pub(crate) fn push_rows(
    params: &Parameters,
    sym_len: usize,
    sink: &mut Hybrid<RfcField>,
    zeros: &[u8],
) {
    debug_assert_eq!(zeros.len(), sym_len);
    let mut support: Vec<u32> = Vec::new();
    let mut coeffs: Vec<Elem<RfcField>> = Vec::new();
    for row in rows(params) {
        support.clear();
        coeffs.clear();
        for (column, coefficient) in row {
            support.push(column);
            coeffs.push(coefficient);
        }
        sink.push_deferred_field_row(&support, &coeffs, zeros);
    }
}
