//! The stateful source-block decoder (RFC 6330 §5.4, compliance §5.8).
//!
//! Every accepted symbol becomes one `G_ENC` row of a persistent
//! `gfm::hybrid::Hybrid` that already carries the pre-code rows and the zero
//! padding rows of ISIs `K..K'-1`, with the `P` PI columns `W..L`
//! initially inactive. Rank deficiency is *status*: the decoder stays
//! open and a later symbol can complete the same instance. Duplicated
//! ESIs dedupe; conflicting bytes for one ESI are rejected. Extra
//! independent equations are retained and fed to the solver's
//! rank-profile selection.
//!
//! Accepted payloads live in one flat slab reserved to the `L` rows the
//! solve can ever need, so steady-state ingest after construction
//! allocates nothing until the caller pushes beyond `L` distinct symbols
//! prior to completion. Once complete, all `L` intermediate symbols are
//! uniquely determined and subsequent pushes are verified directly against
//! the solved intermediates in `O(deg)` time with zero allocations and
//! bounded memory.

use alloc::vec;
use alloc::vec::Vec;

use fgf::ops;
use gfm::dense::Matrix;
use gfm::hybrid::Hybrid;

use crate::RfcField;
use crate::constraints;
use crate::error::{DecodeError, ParameterError};
use crate::id::EncodingSymbolId;
use crate::parameters::Parameters;
use crate::tuple::{enc_support_unsorted, tuple};

/// Insert-only open-addressed map from accepted ESIs to their slab
/// slots. Each occupied cell packs `(esi << 32) | slot`; probing is
/// linear over a power-of-two table seeded by a multiplicative hash.
///
/// The table is sized so every slot the solve can ever need (`L`) fits
/// below half load, keeping steady-state ingest allocation-free; growth
/// past that rehashes, which is ordinary capacity growth, not steady
/// state.
#[derive(Debug)]
struct EsiIndex {
    /// Packed cells; [`EsiIndex::EMPTY`] marks vacancy.
    slots: Vec<u64>,
    /// `slots.len() - 1`; turns probes into wraps.
    mask: u64,
    /// Accepted symbol count and the next slot to hand out.
    count: usize,
}

impl EsiIndex {
    /// The vacant-cell sentinel; no packed entry can collide with it
    /// because ESIs are 24 bits and slots fit well below 32.
    const EMPTY: u64 = u64::MAX;

    /// An empty table able to hold `expected` entries without growing.
    fn with_capacity(expected: usize) -> Self {
        let len = expected.next_power_of_two().max(64);
        Self {
            slots: vec![Self::EMPTY; len],
            mask: (len - 1) as u64,
            count: 0,
        }
    }

    /// The probe start for `esi`: the golden-ratio multiplier spreads
    /// sequential repair traffic across the table's high bits.
    #[inline]
    fn cell(esi: u32) -> u64 {
        (u64::from(esi).wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 32
    }

    /// The slot holding `esi`, if accepted before.
    fn find(&self, esi: u32) -> Option<u32> {
        let mut i = Self::cell(esi) & self.mask;
        loop {
            let packed = self.slots[i as usize];
            if packed == Self::EMPTY {
                return None;
            }
            if (packed >> 32) as u32 == esi {
                return Some(packed as u32);
            }
            i = (i + 1) & self.mask;
        }
    }

    /// Records `esi` under the next slot. The caller must have missed on
    /// [`Self::find`] first; doubles the table at half load.
    fn insert(&mut self, esi: u32) -> u32 {
        if self.count * 2 >= self.slots.len() {
            self.grow();
        }
        let slot = self.count as u32;
        let mut i = Self::cell(esi) & self.mask;
        while self.slots[i as usize] != Self::EMPTY {
            i = (i + 1) & self.mask;
        }
        self.slots[i as usize] = (u64::from(esi) << 32) | u64::from(slot);
        self.count += 1;
        slot
    }

    /// Redistributes every entry into a doubled table. No deletions
    /// exist, so linear probing needs no tombstones.
    fn grow(&mut self) {
        let old = core::mem::take(&mut self.slots);
        let len = old.len() * 2;
        self.slots = vec![Self::EMPTY; len];
        self.mask = (len - 1) as u64;
        for packed in old {
            if packed != Self::EMPTY {
                let mut i = Self::cell((packed >> 32) as u32) & self.mask;
                while self.slots[i as usize] != Self::EMPTY {
                    i = (i + 1) & self.mask;
                }
                self.slots[i as usize] = packed;
            }
        }
    }
}

/// The state of a decoding attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeStatus {
    /// The system is rank-deficient but consistent; more symbols may
    /// complete it. `rank` is the rank of the last attempt, if any.
    NeedMoreSymbols {
        /// Distinct ESIs accepted so far.
        received: usize,
        /// Rank of the most recent solve attempt.
        rank: Option<usize>,
    },
    /// All `K` source symbols are recovered.
    Complete,
}

/// Lazily allocated inactivation-solver state, created only once a repair
/// symbol arrives or an incomplete [`SourceBlockDecoder::try_decode`] runs.
///
/// Systematic source symbols (`esi < K`) live directly in
/// [`SourceBlockDecoder::decoded`] indexed by `source_seen`, so lossless
/// blocks never allocate `Hybrid`, `Matrix`, or pre-code equations, and even
/// lossy blocks keep systematic traffic off the open-addressed repair index.
#[derive(Debug)]
struct SolverState {
    /// Accepted repair-ESI → `repair_slab` slot index (only `esi >= K`).
    repair_index: EsiIndex,
    /// Flat accepted repair-symbol storage, one `T`-byte row per slot.
    repair_slab: Vec<u8>,
    hybrid: Hybrid<RfcField>,
    values: Matrix<RfcField>,
    /// Whether `values` currently holds the solved `L` intermediate symbols.
    values_solved: bool,
    determined: Vec<bool>,
    /// Preallocated symbol buffer for zero-alloc post-completion verification.
    verify_buf: Vec<u8>,
}

/// A decoder for one source block of `K` symbols of `T` octets.
#[derive(Debug)]
pub struct SourceBlockDecoder {
    k: u32,
    params: Parameters,
    symbol_size: usize,
    /// Direct `K*T` source-block buffer: systematic symbols (`esi < K`) land
    /// straight in place, and missing source symbols are regenerated here on
    /// full-rank completion.
    decoded: Vec<u8>,
    /// Bitset marking which source ESIs `0..K` have been directly accepted.
    source_seen: Vec<u64>,
    /// Number of distinct source ESIs `0..K` accepted so far.
    source_count: u32,
    scratch: [u32; 33],
    rank: Option<usize>,
    complete: bool,
    solver: Option<SolverState>,
}

impl SourceBlockDecoder {
    /// Creates a decoder for `k` symbols of `symbol_size` octets.
    ///
    /// Source symbols land directly in the `K*T` output buffer; the `L x L`
    /// inactivation solver and pre-code equations are constructed lazily only
    /// if a repair symbol arrives or [`Self::try_decode`] is called before
    /// completion. All 32-bit/64-bit storage bounds are still validated
    /// upfront so later solver materialization cannot overflow.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid `K`, zero symbol size, or sizing overflow.
    pub fn new(k: u32, symbol_size: usize) -> Result<Self, ParameterError> {
        if symbol_size == 0 {
            return Err(ParameterError::InvalidGeometry {
                reason: "symbol size must be positive",
            });
        }
        let params = Parameters::for_k(k)?;
        let sym_len = symbol_size;
        let rows_needed = usize::try_from(params.l).map_err(|_| ParameterError::Overflow {
            what: "decoder storage",
        })?;
        // Pre-validate slab and dense `Matrix<RfcField>` geometry upfront so
        // oversized 32-bit geometries return a typed error immediately while
        // keeping lossless construction free of solver allocations.
        let _slab_bytes = rows_needed
            .checked_mul(sym_len)
            .ok_or(ParameterError::Overflow {
                what: "decoder storage",
            })?;
        let pitch = sym_len
            .checked_next_multiple_of(64)
            .ok_or(ParameterError::Overflow {
                what: "decoder storage",
            })?;
        let storage_ok = rows_needed
            .checked_mul(pitch)
            .and_then(|n| n.checked_add(63))
            .is_some_and(|n| isize::try_from(n).is_ok());
        if !storage_ok {
            return Err(ParameterError::Overflow {
                what: "decoder storage",
            });
        }
        let decoded_bytes = (k as usize) * sym_len;
        Ok(Self {
            k,
            params,
            symbol_size,
            decoded: vec![0u8; decoded_bytes],
            source_seen: vec![0u64; (k as usize).div_ceil(64)],
            source_count: 0,
            scratch: [0u32; 33],
            rank: None,
            complete: false,
            solver: None,
        })
    }

    #[inline]
    fn is_source_seen(&self, esi: u32) -> bool {
        let word = (esi >> 6) as usize;
        let bit = esi & 63;
        ((self.source_seen[word] >> bit) & 1) != 0
    }

    #[inline]
    fn mark_source_seen(&mut self, esi: u32) {
        let word = (esi >> 6) as usize;
        let bit = esi & 63;
        self.source_seen[word] |= 1u64 << bit;
    }

    /// Lazily constructs `Hybrid`, `Matrix`, pre-code, padding, and replays
    /// every already-accepted source symbol from `self.decoded`.
    fn ensure_solver(&mut self) -> &mut SolverState {
        if self.solver.is_none() {
            let rows_needed = self.params.l as usize;
            let sym_len = self.symbol_size;
            let slab_bytes = rows_needed * sym_len;
            let values = Matrix::<RfcField>::zeros(rows_needed, sym_len)
                .expect("decoder storage validated in SourceBlockDecoder::new");
            let initial: Vec<u32> = (self.params.w..self.params.l).collect();
            let mut hybrid =
                Hybrid::<RfcField>::with_initial_inactive(rows_needed, sym_len, &initial);
            let zeros = vec![0u8; sym_len];
            constraints::push_precode(&self.params, sym_len, &mut hybrid, &zeros);
            for isi in self.k..self.params.k_prime {
                constraints::push_symbol_row(
                    &self.params,
                    isi,
                    &zeros,
                    &mut hybrid,
                    &mut self.scratch,
                );
            }
            // Stream every source symbol already received in `self.decoded`.
            for (word_idx, &word) in self.source_seen.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let bit = bits.trailing_zeros();
                    let esi = (word_idx as u32) * 64 + bit;
                    let start = esi as usize * sym_len;
                    constraints::push_symbol_row(
                        &self.params,
                        esi,
                        &self.decoded[start..start + sym_len],
                        &mut hybrid,
                        &mut self.scratch,
                    );
                    bits &= bits - 1;
                }
            }
            self.solver = Some(SolverState {
                repair_index: EsiIndex::with_capacity(rows_needed.saturating_mul(2)),
                repair_slab: Vec::with_capacity(slab_bytes),
                hybrid,
                values,
                values_solved: false,
                determined: vec![false; rows_needed],
                verify_buf: zeros,
            });
        }
        self.solver.as_mut().expect("solver initialized above")
    }

    /// The block's symbol count `K`.
    #[must_use]
    pub const fn source_symbols(&self) -> u32 {
        self.k
    }

    /// Distinct ESIs accepted into the equation system.
    #[must_use]
    pub fn received(&self) -> usize {
        self.source_count as usize
            + self
                .solver
                .as_ref()
                .map_or(0, |solver| solver.repair_index.count)
    }

    /// Whether all `K` source symbols are recovered.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// The recovered `K*T`-octet source block, once [`Self::is_complete`].
    #[must_use]
    pub fn source_block(&self) -> Option<&[u8]> {
        if self.complete {
            Some(&self.decoded)
        } else {
            None
        }
    }

    /// Accepts one encoding symbol. Identical duplicates are idempotent;
    /// conflicting duplicates are rejected. Once `received >= K`, each new
    /// distinct symbol triggers a solve attempt until full rank is reached
    /// (or completes immediately without solving when all `K` systematic
    /// source symbols arrive with no loss).
    ///
    /// Once [`DecodeStatus::Complete`], any newly arriving ESI is verified
    /// directly against the recovered block (`esi < K`) or solved intermediate
    /// symbols (`esi >= K`) without growing decoder memory: consistent symbols
    /// return `Ok(DecodeStatus::Complete)`, while any contradicting symbol is
    /// rejected atomically with [`DecodeError::InconsistentSymbols`] without
    /// discarding the already-recovered block.
    ///
    /// # Errors
    ///
    /// [`DecodeError`] on wrong symbol size, conflicting duplicate data, or
    /// algebraic inconsistency.
    ///
    /// # Panics
    ///
    /// Never: `enc_support_unsorted` is non-empty for every valid `RaptorQ` tuple.
    pub fn push(
        &mut self,
        esi: EncodingSymbolId,
        symbol: &[u8],
    ) -> Result<DecodeStatus, DecodeError> {
        if symbol.len() != self.symbol_size {
            return Err(DecodeError::WrongSymbolSize {
                expected: self.symbol_size,
                got: symbol.len(),
            });
        }
        let value = esi.get();
        if value < self.k {
            return self.push_source(value, symbol);
        }
        self.push_repair(esi, symbol)
    }

    fn push_source(&mut self, value: u32, symbol: &[u8]) -> Result<DecodeStatus, DecodeError> {
        let start = value as usize * self.symbol_size;
        if self.is_source_seen(value) {
            if &self.decoded[start..start + self.symbol_size] == symbol {
                return Ok(self.status());
            }
            return Err(DecodeError::ConflictingSymbol { esi: value });
        }
        if self.complete {
            // `self.decoded` already holds the unique recovered source symbol.
            if &self.decoded[start..start + self.symbol_size] == symbol {
                return Ok(DecodeStatus::Complete);
            }
            return Err(DecodeError::InconsistentSymbols);
        }
        self.decoded[start..start + self.symbol_size].copy_from_slice(symbol);
        self.mark_source_seen(value);
        self.source_count += 1;
        if let Some(solver) = &mut self.solver {
            constraints::push_symbol_row(
                &self.params,
                value,
                &self.decoded[start..start + self.symbol_size],
                &mut solver.hybrid,
                &mut self.scratch,
            );
            if self.source_count as usize + solver.repair_index.count >= self.k as usize {
                return self.attempt_solve();
            }
            return Ok(self.status());
        }
        // Lossless systematic fast path: RFC 6330 guarantees the K source
        // rows plus pre-code and padding form a consistent rank-L system.
        if self.source_count == self.k {
            self.rank = Some(self.params.l as usize);
            self.complete = true;
            return Ok(DecodeStatus::Complete);
        }
        Ok(self.status())
    }

    fn push_repair(
        &mut self,
        esi: EncodingSymbolId,
        symbol: &[u8],
    ) -> Result<DecodeStatus, DecodeError> {
        let value = esi.get();
        if let Some(solver) = &self.solver
            && let Some(slot) = solver.repair_index.find(value)
        {
            let start = slot as usize * self.symbol_size;
            if &solver.repair_slab[start..start + self.symbol_size] == symbol {
                return Ok(self.status());
            }
            return Err(DecodeError::ConflictingSymbol { esi: value });
        }
        if self.complete {
            // If completed via the 0%-loss shortcut, solve intermediates once
            // from the known source block before verifying post-completion repairs.
            let needs_solve = self
                .solver
                .as_ref()
                .is_none_or(|solver| !solver.values_solved);
            if needs_solve {
                let l = self.params.l as usize;
                let solver = self.ensure_solver();
                let rank = solver
                    .hybrid
                    .solve_into(&mut solver.values, &mut solver.determined)
                    .expect("complete source block is guaranteed solvable");
                debug_assert_eq!(rank, l);
                solver.values_solved = true;
            }
            let isi = esi.to_internal(self.k, self.params.k_prime).get();
            let t = tuple(&self.params, isi);
            let support = enc_support_unsorted(&self.params, &t, &mut self.scratch);
            let (&first, rest) = support.split_first().expect("Enc support is non-empty");
            let solver = self.solver.as_mut().expect("solver initialized above");
            solver
                .verify_buf
                .copy_from_slice(solver.values.row(first as usize));
            for &index in rest {
                ops::add_assign::<RfcField>(
                    &mut solver.verify_buf,
                    solver.values.row(index as usize),
                );
            }
            if solver.verify_buf.as_slice() == symbol {
                return Ok(DecodeStatus::Complete);
            }
            return Err(DecodeError::InconsistentSymbols);
        }

        let params = self.params;
        let sym_len = self.symbol_size;
        let k = self.k;
        let isi = esi.to_internal(k, params.k_prime).get();
        let source_count = self.source_count as usize;
        let mut scratch = self.scratch;
        let total_received = {
            let solver = self.ensure_solver();
            let slot = solver.repair_index.insert(value);
            solver.repair_slab.extend_from_slice(symbol);
            let start = slot as usize * sym_len;
            constraints::push_symbol_row(
                &params,
                isi,
                &solver.repair_slab[start..start + sym_len],
                &mut solver.hybrid,
                &mut scratch,
            );
            source_count + solver.repair_index.count
        };
        self.scratch = scratch;
        if total_received >= k as usize {
            self.attempt_solve()
        } else {
            Ok(self.status())
        }
    }

    /// Forces a solve attempt regardless of the received count — including
    /// after completion, where a re-solve re-verifies every retained equation.
    ///
    /// # Errors
    ///
    /// [`DecodeError::InconsistentSymbols`] if the retained equation system is
    /// algebraically unsatisfiable.
    pub fn try_decode(&mut self) -> Result<DecodeStatus, DecodeError> {
        if self.complete && self.solver.is_none() {
            self.rank = Some(self.params.l as usize);
            return Ok(DecodeStatus::Complete);
        }
        self.ensure_solver();
        self.attempt_solve()
    }

    /// The current status without solving.
    #[must_use]
    pub fn status(&self) -> DecodeStatus {
        if self.complete {
            DecodeStatus::Complete
        } else {
            DecodeStatus::NeedMoreSymbols {
                received: self.received(),
                rank: self.rank,
            }
        }
    }

    fn attempt_solve(&mut self) -> Result<DecodeStatus, DecodeError> {
        let l = self.params.l as usize;
        let received = self.received();
        let solver = self.solver.as_mut().expect("attempt_solve requires solver");
        let Ok(rank) = solver
            .hybrid
            .solve_into(&mut solver.values, &mut solver.determined)
        else {
            self.complete = false;
            self.rank = None;
            solver.values_solved = false;
            return Err(DecodeError::InconsistentSymbols);
        };
        self.rank = Some(rank);
        if rank != l {
            return Ok(DecodeStatus::NeedMoreSymbols {
                received,
                rank: self.rank,
            });
        }
        solver.values_solved = true;
        // Full rank: regenerate only missing source symbols from intermediates;
        // already-received source symbols already reside in place in `self.decoded`.
        let mut scratch = [0u32; 33];
        for m in 0..self.k {
            let word = (m >> 6) as usize;
            let bit = m & 63;
            if ((self.source_seen[word] >> bit) & 1) != 0 {
                continue;
            }
            let start = m as usize * self.symbol_size;
            let row = &mut self.decoded[start..start + self.symbol_size];
            let t = tuple(&self.params, m);
            let support = enc_support_unsorted(&self.params, &t, &mut scratch);
            let (&first, rest) = support.split_first().expect("Enc support is non-empty");
            row.copy_from_slice(solver.values.row(first as usize));
            for &index in rest {
                ops::add_assign::<RfcField>(row, solver.values.row(index as usize));
            }
        }
        self.complete = true;
        Ok(DecodeStatus::Complete)
    }
}
