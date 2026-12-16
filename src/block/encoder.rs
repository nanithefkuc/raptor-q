//! The systematic source-block encoder (RFC 6330 §§5.3.2–5.3.4).
//!
//! `K` source symbols are padded to `K'`, the `L x L` constraint system is
//! streamed into `gfm::hybrid::Hybrid` with the `P` PI columns `W..L` initially
//! inactive, solved once for the `L` intermediate symbols, and every
//! encoding symbol — systematic or repair — is then a supported XOR of
//! intermediates ([`crate::tuple::enc_support`]), all coefficients one.

use alloc::vec;
use alloc::vec::Vec;

use fgf::ops;
use gfm::dense::Matrix;
use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::constraints;
use crate::error::{EncodeError, ParameterError};
use crate::id::EncodingSymbolId;
use crate::parameters::Parameters;
use crate::tuple::{enc_support_unsorted, tuple};

/// Validates that an `L x symbol_size` dense `gfm::dense::Matrix<RfcField>`
/// fits without capacity overflow on 32-bit and 64-bit targets.
fn validate_encoder_storage(params: Parameters, symbol_size: usize) -> Result<(), ParameterError> {
    let rows = usize::try_from(params.l).map_err(|_| ParameterError::Overflow {
        what: "encoder storage",
    })?;
    let pitch = symbol_size
        .checked_next_multiple_of(64)
        .ok_or(ParameterError::Overflow {
            what: "encoder storage",
        })?;
    let storage_ok = rows
        .checked_mul(pitch)
        .and_then(|n| n.checked_add(63))
        .is_some_and(|n| isize::try_from(n).is_ok());
    if !storage_ok {
        return Err(ParameterError::Overflow {
            what: "encoder storage",
        });
    }
    Ok(())
}

/// Reusable `Hybrid` factorization keyed by `K'` for multi-block
/// [`crate::ObjectEncoder`] instances.
///
/// The pre-code rows (`0..S+H`) and `G_ENC` coefficient rows (`S+H..L`)
/// depend solely on `K'`, never on `K` or payload bytes. After the first
/// block with a given `K'` solves, subsequent blocks with the same `K'`
/// replace only the source-symbol payloads via [`Hybrid::replace_rhs`] and
/// replay the cached elimination analysis via [`Hybrid::resolve_into`].
#[derive(Debug)]
pub(crate) struct CachedBlockSolver {
    k_prime: u32,
    hybrid: Hybrid<RfcField>,
    determined: Vec<bool>,
    zeros: Vec<u8>,
    precode_rows: usize,
    dirty_up_to: u32,
    solved: bool,
}

impl CachedBlockSolver {
    /// Creates an unfactored solver shell for extended source count `params.k_prime`.
    pub(crate) fn new(params: Parameters, symbol_size: usize) -> Self {
        let l = params.l as usize;
        let initial: Vec<u32> = (params.w..params.l).collect();
        let hybrid = Hybrid::<RfcField>::with_initial_inactive(l, symbol_size, &initial);
        Self {
            k_prime: params.k_prime,
            hybrid,
            determined: vec![false; l],
            zeros: vec![0u8; symbol_size],
            precode_rows: (params.s + params.h) as usize,
            dirty_up_to: 0,
            solved: false,
        }
    }

    #[inline]
    pub(crate) const fn k_prime(&self) -> u32 {
        self.k_prime
    }

    /// Solves the `L` intermediate symbols for one block sharing `self.k_prime`.
    pub(crate) fn solve_block(
        &mut self,
        params: Parameters,
        k: u32,
        symbol_size: usize,
        extended: &[u8],
    ) -> Result<Matrix<RfcField>, EncodeError> {
        debug_assert_eq!(params.k_prime, self.k_prime);
        let l = params.l as usize;
        let mut values = Matrix::<RfcField>::zeros(l, symbol_size)
            .map_err(|_| EncodeError::InternalInvariant)?;
        let rank = if self.solved {
            for isi in 0..k {
                let start = isi as usize * symbol_size;
                self.hybrid.replace_rhs(
                    self.precode_rows + isi as usize,
                    &extended[start..start + symbol_size],
                );
            }
            // If an earlier block had KL = KS + 1 symbols sharing the same K',
            // zero the now-padding row(s) before replaying.
            for isi in k..self.dirty_up_to {
                self.hybrid
                    .replace_rhs(self.precode_rows + isi as usize, &self.zeros);
            }
            self.dirty_up_to = k;
            self.hybrid
                .resolve_into(&mut values, &mut self.determined)
                .map_err(|_| EncodeError::InternalInvariant)?
        } else {
            constraints::push_precode(&params, symbol_size, &mut self.hybrid, &self.zeros);
            let mut scratch = [0u32; 33];
            for isi in 0..params.k_prime {
                let start = isi as usize * symbol_size;
                constraints::push_symbol_row(
                    &params,
                    isi,
                    &extended[start..start + symbol_size],
                    &mut self.hybrid,
                    &mut scratch,
                );
            }
            let rank = self
                .hybrid
                .solve_into(&mut values, &mut self.determined)
                .map_err(|_| EncodeError::InternalInvariant)?;
            self.dirty_up_to = k;
            self.solved = true;
            rank
        };
        if rank != l {
            return Err(EncodeError::InternalInvariant);
        }
        Ok(values)
    }
}

/// An encoder for one source block of `K` symbols of `T` octets.
#[derive(Debug)]
pub struct SourceBlockEncoder {
    k: u32,
    params: Parameters,
    symbol_size: usize,
    /// The `K'*T` extended source block: source bytes then zero padding.
    extended: Vec<u8>,
    intermediates: Option<Matrix<RfcField>>,
    scratch: [u32; 33],
}

impl SourceBlockEncoder {
    /// Validates and wraps a source block.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid `K`, zero symbol size, sizing overflow,
    /// or slice length differing from `K * T`.
    pub fn new(k: u32, symbol_size: usize, source: &[u8]) -> Result<Self, ParameterError> {
        if symbol_size == 0 {
            return Err(ParameterError::InvalidGeometry {
                reason: "symbol size must be positive",
            });
        }
        let expected = u64::from(k)
            .checked_mul(symbol_size as u64)
            .ok_or(ParameterError::Overflow { what: "block size" })?;
        if expected != source.len() as u64 {
            return Err(ParameterError::InvalidGeometry {
                reason: "source block must be exactly K*T octets",
            });
        }
        let params = Parameters::for_k(k)?;
        let extended_len = usize::try_from(params.k_prime)
            .ok()
            .and_then(|kp| kp.checked_mul(symbol_size))
            .ok_or(ParameterError::Overflow {
                what: "extended source block",
            })?;
        validate_encoder_storage(params, symbol_size)?;
        let mut extended = vec![0u8; extended_len];
        extended[..source.len()].copy_from_slice(source);
        Ok(Self {
            k,
            params,
            symbol_size,
            extended,
            intermediates: None,
            scratch: [0; 33],
        })
    }

    /// Internal constructor taking an already-allocated `K'*T` zero-padded
    /// extended source block directly, avoiding an intermediate slab copy in
    /// [`crate::ObjectEncoder::new`].
    pub(crate) fn from_extended(
        k: u32,
        symbol_size: usize,
        params: Parameters,
        extended: Vec<u8>,
    ) -> Result<Self, ParameterError> {
        debug_assert_eq!(extended.len(), params.k_prime as usize * symbol_size);
        validate_encoder_storage(params, symbol_size)?;
        Ok(Self {
            k,
            params,
            symbol_size,
            extended,
            intermediates: None,
            scratch: [0; 33],
        })
    }

    /// The block's symbol count `K`.
    #[must_use]
    pub const fn source_symbols(&self) -> u32 {
        self.k
    }

    #[inline]
    pub(crate) const fn params(&self) -> Parameters {
        self.params
    }

    #[inline]
    pub(crate) const fn is_prepared(&self) -> bool {
        self.intermediates.is_some()
    }

    /// Prepares intermediates using a shared multi-block [`CachedBlockSolver`].
    pub(crate) fn ensure_prepared_with(
        &mut self,
        solver: &mut CachedBlockSolver,
    ) -> Result<(), EncodeError> {
        if self.intermediates.is_some() {
            return Ok(());
        }
        let values = solver.solve_block(self.params, self.k, self.symbol_size, &self.extended)?;
        self.intermediates = Some(values);
        Ok(())
    }

    /// Writes the encoding symbol with ID `esi` into `out`.
    ///
    /// Source ESIs (`< K`) return the original source octets (including
    /// any coding padding of the final symbol; packet builders may omit
    /// that tail per RFC 6330 §4.4.2). Repair ESIs produce the systematic
    /// `RaptorQ` repair symbol. Solving happens once, lazily.
    ///
    /// # Errors
    ///
    /// [`EncodeError::WrongBufferSize`] unless `out.len() == T`;
    /// [`EncodeError::InternalInvariant`] if the guaranteed-solvable
    /// source system failed (an implementation defect).
    /// # Panics
    ///
    /// Never: failures are returned as errors.
    pub fn encode_into(
        &mut self,
        esi: EncodingSymbolId,
        out: &mut [u8],
    ) -> Result<(), EncodeError> {
        if out.len() != self.symbol_size {
            return Err(EncodeError::WrongBufferSize {
                expected: self.symbol_size,
                got: out.len(),
            });
        }
        let esi_value = esi.get();
        if esi_value < self.k {
            let start = esi_value as usize * self.symbol_size;
            out.copy_from_slice(&self.extended[start..start + self.symbol_size]);
            return Ok(());
        }
        self.ensure_prepared()?;
        let values = self.intermediates.as_ref().expect("prepared above");
        let isi = esi.to_internal(self.k, self.params.k_prime).get();
        let t = tuple(&self.params, isi);
        let support = enc_support_unsorted(&self.params, &t, &mut self.scratch);
        let (&first, rest) = support.split_first().expect("Enc support is non-empty");
        out.copy_from_slice(values.row(first as usize));
        for &index in rest {
            ops::add_assign::<RfcField>(out, values.row(index as usize));
        }
        Ok(())
    }

    /// Solves the intermediate symbols if not yet solved.
    fn ensure_prepared(&mut self) -> Result<(), EncodeError> {
        if self.intermediates.is_some() {
            return Ok(());
        }
        let params = self.params;
        let sym_len = self.symbol_size;
        let l = params.l as usize;
        let zeros = vec![0u8; sym_len];
        let initial: Vec<u32> = (params.w..params.l).collect();
        let mut hybrid = Hybrid::<RfcField>::with_initial_inactive(l, sym_len, &initial);
        constraints::push_precode(&params, sym_len, &mut hybrid, &zeros);
        let mut scratch = [0u32; 33];
        for isi in 0..params.k_prime {
            let start = isi as usize * sym_len;
            constraints::push_symbol_row(
                &params,
                isi,
                &self.extended[start..start + sym_len],
                &mut hybrid,
                &mut scratch,
            );
        }
        let mut values =
            Matrix::<RfcField>::zeros(l, sym_len).map_err(|_| EncodeError::InternalInvariant)?;
        let mut determined = vec![false; l];
        let rank = hybrid
            .solve_into(&mut values, &mut determined)
            .map_err(|_| EncodeError::InternalInvariant)?;
        if rank != l {
            return Err(EncodeError::InternalInvariant);
        }
        self.intermediates = Some(values);
        Ok(())
    }
}
