//! The streamed constraint rows of the solve matrix `A`
//! (RFC 6330 §5.3.3.4.2, Figure 5), emitted in stable RFC order:
//!
//! 1. `S` binary LDPC rows `G_LDPC,1 | I_S | G_LDPC,2`, RHS zero;
//! 2. `H` field-valued HDPC rows `G_HDPC | I_H`, RHS zero;
//! 3. one binary `G_ENC` row per encoding symbol, RHS the symbol.
//!
//! No full `A`, `MT`, or `GAMMA` is ever materialized.

pub mod hdpc;
pub mod ldpc;

use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::parameters::Parameters;
use crate::tuple::{enc_support, tuple};

/// Streams the `S + H` pre-coding rows into `sink` with zero RHS.
pub(crate) fn push_precode(
    params: &Parameters,
    sym_len: usize,
    sink: &mut Hybrid<RfcField>,
    zeros: &[u8],
) {
    ldpc::push_rows(params, sym_len, sink, zeros);
    hdpc::push_rows(params, sym_len, sink, zeros);
}

/// Streams the `G_ENC` row of internal symbol `isi` with right-hand side
/// `rhs` into `sink`.
pub(crate) fn push_symbol_row(
    params: &Parameters,
    isi: u32,
    rhs: &[u8],
    sink: &mut Hybrid<RfcField>,
    scratch: &mut [u32; 33],
) {
    let t = tuple(params, isi);
    sink.push_binary_row(enc_support(params, &t, scratch), rhs);
}
