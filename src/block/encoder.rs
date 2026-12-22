//! The systematic source-block encoder (RFC 6330 §§5.3.2–5.3.4).
//!
//! `K` source symbols are padded to `K'`, the `L x L` constraint system is
//! streamed into `gfm::hybrid::Hybrid` with the `P` PI columns `W..L` initially
//! inactive, solved once for the `L` intermediate symbols, and every
//! encoding symbol — systematic or repair — is then a supported XOR of
//! intermediates ([`crate::tuple::enc_support`]), all coefficients one.

use alloc::vec;
use alloc::vec::Vec;

use gfm::dense::Matrix;
use gfm::hybrid::{Hybrid, HybridPlan, HybridPlanScratch};

use crate::RfcField;
use crate::constraints;
use crate::error::{EncodeError, ParameterError};
use crate::id::EncodingSymbolId;
use crate::parameters::Parameters;
use crate::tuple::{enc_support_unsorted, tuple};

/// Validates `symbol_size > 0` and `k * symbol_size == source_len`.
fn validate_source_slice(
    k: u32,
    symbol_size: usize,
    source_len: usize,
) -> Result<(), ParameterError> {
    if symbol_size == 0 {
        return Err(ParameterError::InvalidGeometry {
            reason: "symbol size must be positive",
        });
    }
    let expected = u64::from(k)
        .checked_mul(symbol_size as u64)
        .ok_or(ParameterError::Overflow { what: "block size" })?;
    if expected != source_len as u64 {
        return Err(ParameterError::InvalidGeometry {
            reason: "source block must be exactly K*T octets",
        });
    }
    Ok(())
}

/// Validates that the `K' * symbol_size` extended geometry and `L x symbol_size`
/// dense `gfm::dense::Matrix<RfcField>` fit without capacity overflow on
/// 32-bit and 64-bit targets.
fn validate_extended_storage(params: Parameters, symbol_size: usize) -> Result<(), ParameterError> {
    let _extended_len = usize::try_from(params.k_prime)
        .ok()
        .and_then(|kp| kp.checked_mul(symbol_size))
        .ok_or(ParameterError::Overflow {
            what: "extended source block",
        })?;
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

/// A compiled, symbol-size-independent RFC 6330 encoding plan for a fixed
/// source-symbol count `K`.
///
/// The RFC 6330 constraint system depends solely on `K'`, never on symbol size
/// `T` or source payload bytes. Precompiling an [`EncodingPlan`] once lets
/// [`SourceBlockEncoder::with_plan`] solve blocks — even across distinct symbol
/// sizes — without repeating sparse scheduling or dense factorization.
#[derive(Debug)]
pub struct EncodingPlan {
    k: u32,
    params: Parameters,
    plan: HybridPlan<RfcField>,
}

impl EncodingPlan {
    /// Compiles a reusable encoding plan for source blocks of `k` symbols.
    ///
    /// # Errors
    ///
    /// [`ParameterError::UnsupportedK`] if `k == 0` or `k > 56_403`.
    ///
    /// # Panics
    ///
    /// Never: every valid RFC 6330 constraint matrix has full rank `L`.
    pub fn new(k: u32) -> Result<Self, ParameterError> {
        let params = Parameters::for_k(k)?;
        Ok(Self::compile(k, params))
    }

    /// Compiles a reusable plan keyed by `params`, allowing multi-block callers
    /// to share one compiled plan across distinct `K` values mapping to `K'`.
    pub(crate) fn from_params(params: Parameters) -> Self {
        Self::compile(params.k_prime, params)
    }

    fn compile(k: u32, params: Parameters) -> Self {
        let l = params.l as usize;
        let initial: Vec<u32> = (params.w..params.l).collect();
        let mut hybrid = Hybrid::<RfcField>::with_initial_inactive(l, 0, &initial);
        hybrid.reserve(l);
        constraints::push_precode(&params, 0, &mut hybrid, &[]);
        let mut scratch = [0u32; 33];
        for isi in 0..params.k_prime {
            constraints::push_symbol_row(&params, isi, &[], &mut hybrid, &mut scratch);
        }
        let plan = hybrid.compile_plan();
        assert_eq!(
            plan.rank(),
            l,
            "RFC 6330 constraint matrix for K'={} must have full rank {l}",
            params.k_prime
        );
        Self { k, params, plan }
    }

    /// The source-symbol count `K` this plan was compiled for.
    #[must_use]
    pub const fn source_symbols(&self) -> u32 {
        self.k
    }

    /// The RFC 6330 extended source-symbol count `K'` (`>= K`).
    #[must_use]
    pub const fn extended_symbols(&self) -> u32 {
        self.params.k_prime
    }

    /// Solves the `L` intermediate symbols for a `k`-symbol source block
    /// (`k <= K'`) against this compiled plan using `scratch`.
    pub(crate) fn solve_block(
        &self,
        k: u32,
        symbol_size: usize,
        source: &[u8],
        scratch: &mut HybridPlanScratch<RfcField>,
    ) -> Result<Matrix<RfcField>, EncodeError> {
        debug_assert!(k <= self.params.k_prime);
        debug_assert_eq!(source.len(), k as usize * symbol_size);
        let l = self.params.l as usize;
        let precode_rows = (self.params.s + self.params.h) as usize;
        let mut values = Matrix::<RfcField>::zeros(l, symbol_size)
            .map_err(|_| EncodeError::InternalInvariant)?;
        let rank = self
            .plan
            .solve_rows_into(
                |row| {
                    let isi = row.checked_sub(precode_rows)?;
                    if isi < k as usize {
                        let start = isi * symbol_size;
                        Some(&source[start..start + symbol_size])
                    } else {
                        None
                    }
                },
                symbol_size,
                &mut values,
                scratch,
            )
            .map_err(|_| EncodeError::InternalInvariant)?;
        if rank != l {
            return Err(EncodeError::InternalInvariant);
        }
        Ok(values)
    }
}

/// Reusable compiled encoding plan keyed by `K'` for multi-block
/// [`crate::ObjectEncoder`] instances.
///
/// The pre-code rows (`0..S+H`) and `G_ENC` coefficient rows (`S+H..L`)
/// depend solely on `K'`, never on `K` or payload bytes. Compiling one
/// [`EncodingPlan`] per distinct `K'` lets subsequent blocks replay the
/// compiled schedule and dense factorization via [`HybridPlan::solve_rows_into`]
/// using a shared [`HybridPlanScratch`].
#[derive(Debug)]
pub(crate) struct CachedBlockPlan {
    k_prime: u32,
    plan: EncodingPlan,
}

impl CachedBlockPlan {
    /// Compiles a reusable plan for extended source count `params.k_prime`.
    pub(crate) fn new(params: Parameters) -> Self {
        Self {
            k_prime: params.k_prime,
            plan: EncodingPlan::from_params(params),
        }
    }

    #[inline]
    pub(crate) const fn k_prime(&self) -> u32 {
        self.k_prime
    }

    /// Solves the `L` intermediate symbols for one block sharing `self.k_prime`.
    pub(crate) fn solve_block(
        &self,
        k: u32,
        symbol_size: usize,
        source: &[u8],
        scratch: &mut HybridPlanScratch<RfcField>,
    ) -> Result<Matrix<RfcField>, EncodeError> {
        self.plan.solve_block(k, symbol_size, source, scratch)
    }
}

/// Internal source/intermediate storage for [`SourceBlockEncoder`].
#[derive(Debug)]
enum BlockStorage {
    /// Raw `K * T` source octets (zero padding for `K..K'` is implicit) before
    /// any repair symbol is requested.
    Unprepared(Vec<u8>),
    /// Solved `L` intermediate symbols. By RFC 6330 §§5.3.2–5.3.4, every
    /// systematic (`esi < K`) and repair (`esi >= K`) symbol is reproduced
    /// bit-identically by `Enc[K', C, Tuple[K', ISI]]`.
    Prepared(Matrix<RfcField>),
}

/// An encoder for one source block of `K` symbols of `T` octets.
#[derive(Debug)]
pub struct SourceBlockEncoder {
    k: u32,
    params: Parameters,
    symbol_size: usize,
    storage: BlockStorage,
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
        validate_source_slice(k, symbol_size, source.len())?;
        let params = Parameters::for_k(k)?;
        validate_extended_storage(params, symbol_size)?;
        Ok(Self {
            k,
            params,
            symbol_size,
            storage: BlockStorage::Unprepared(source.to_vec()),
            scratch: [0; 33],
        })
    }

    /// Validates and wraps a source block, eagerly solving its intermediate
    /// symbols using a precompiled [`EncodingPlan`].
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on zero symbol size, sizing overflow, or slice length
    /// differing from `plan.source_symbols() * symbol_size`.
    ///
    /// # Panics
    ///
    /// Never: a validated [`EncodingPlan`] is full rank and solvable for every
    /// validated symbol size.
    pub fn with_plan(
        plan: &EncodingPlan,
        symbol_size: usize,
        source: &[u8],
    ) -> Result<Self, ParameterError> {
        validate_source_slice(plan.k, symbol_size, source.len())?;
        validate_extended_storage(plan.params, symbol_size)?;
        let mut scratch = HybridPlanScratch::new();
        let values = plan
            .solve_block(plan.k, symbol_size, source, &mut scratch)
            .expect("validated full-rank RFC 6330 encoding plan");
        Ok(Self {
            k: plan.k,
            params: plan.params,
            symbol_size,
            storage: BlockStorage::Prepared(values),
            scratch: [0; 33],
        })
    }

    /// Internal constructor taking an already-allocated `K*T` source block
    /// directly, avoiding an intermediate slab copy in [`crate::ObjectEncoder::new`].
    pub(crate) fn from_source(
        k: u32,
        symbol_size: usize,
        params: Parameters,
        source: Vec<u8>,
    ) -> Result<Self, ParameterError> {
        debug_assert_eq!(source.len(), k as usize * symbol_size);
        validate_extended_storage(params, symbol_size)?;
        Ok(Self {
            k,
            params,
            symbol_size,
            storage: BlockStorage::Unprepared(source),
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
        matches!(self.storage, BlockStorage::Prepared(_))
    }

    /// Prepares intermediates using a shared multi-block [`CachedBlockPlan`].
    pub(crate) fn ensure_prepared_with(
        &mut self,
        cached: &CachedBlockPlan,
        scratch: &mut HybridPlanScratch<RfcField>,
    ) -> Result<(), EncodeError> {
        let BlockStorage::Unprepared(source) = &self.storage else {
            return Ok(());
        };
        let values = cached.solve_block(self.k, self.symbol_size, source, scratch)?;
        self.storage = BlockStorage::Prepared(values);
        Ok(())
    }

    /// Writes the encoding symbol with ID `esi` into `out`.
    ///
    /// Source ESIs (`< K`) return the original source octets (including
    /// any coding padding of the final symbol; packet builders may omit
    /// that tail per RFC 6330 §4.4.2). Repair ESIs produce the systematic
    /// `RaptorQ` repair symbol. Solving happens once, lazily (or eagerly when
    /// constructed with [`Self::with_plan`]).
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
        if esi_value < self.k
            && let BlockStorage::Unprepared(source) = &self.storage
        {
            let start = esi_value as usize * self.symbol_size;
            out.copy_from_slice(&source[start..start + self.symbol_size]);
            return Ok(());
        }
        self.ensure_prepared()?;
        let BlockStorage::Prepared(values) = &self.storage else {
            unreachable!("ensure_prepared initializes Prepared storage");
        };
        let isi = esi.to_internal(self.k, self.params.k_prime).get();
        let t = tuple(&self.params, isi);
        let support = enc_support_unsorted(&self.params, &t, &mut self.scratch);
        values.gather_rows_into(support, out);
        Ok(())
    }

    /// Solves the intermediate symbols if not yet solved.
    fn ensure_prepared(&mut self) -> Result<(), EncodeError> {
        let BlockStorage::Unprepared(source) = &self.storage else {
            return Ok(());
        };
        let params = self.params;
        let sym_len = self.symbol_size;
        let l = params.l as usize;
        let zeros = vec![0u8; sym_len];
        let initial: Vec<u32> = (params.w..params.l).collect();
        let mut hybrid = Hybrid::<RfcField>::with_initial_inactive(l, sym_len, &initial);
        hybrid.reserve(l);
        constraints::push_precode(&params, sym_len, &mut hybrid, &zeros);
        let mut scratch = [0u32; 33];
        for isi in 0..self.k {
            let start = isi as usize * sym_len;
            constraints::push_symbol_row(
                &params,
                isi,
                &source[start..start + sym_len],
                &mut hybrid,
                &mut scratch,
            );
        }
        for isi in self.k..params.k_prime {
            constraints::push_symbol_row(&params, isi, &zeros, &mut hybrid, &mut scratch);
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
        self.storage = BlockStorage::Prepared(values);
        Ok(())
    }
}
