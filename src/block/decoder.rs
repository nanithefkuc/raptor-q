//! The stateful source-block decoder (RFC 6330 §5.4, compliance §5.8).
//!
//! Every accepted symbol becomes one `G_ENC` row of a persistent
//! `gfm::Hybrid` that already carries the pre-code rows and the zero
//! padding rows of ISIs `K..K'-1`, with the `P` PI columns `W..L`
//! initially inactive. Rank deficiency is *status*: the decoder stays
//! open and a later symbol can complete the same instance. Duplicated
//! ESIs dedupe; conflicting bytes for one ESI are rejected. Extra
//! independent equations are retained and fed to the solver's
//! rank-profile selection.
//!
//! Accepted payloads live in one flat slab reserved to the `L` rows the
//! solve can ever need, so steady-state ingest after construction
//! allocates nothing until the caller pushes beyond `L` distinct symbols.

use alloc::vec;
use alloc::vec::Vec;

use gfm::{Hybrid, Matrix};

use crate::constraints;
use crate::error::{DecodeError, ParameterError};
use crate::id::EncodingSymbolId;
use crate::parameters::Parameters;
use crate::tuple::{enc_support, tuple};
use fgf::Gf8D;
use fgf::ops;

/// Insert-only open-addressed map from accepted ESIs to their slab
/// slots. Each occupied cell packs `(esi << 32) | slot`; probing is
/// linear over a power-of-two table seeded by a multiplicative hash.
///
/// This replaces an earlier sorted-vector index whose `insert` shifted
/// every later element — O(n²) memmove under out-of-order arrival,
/// measured at ~130 ms extra across a max-`K` ingest. The table is
/// sized so every slot the solve can ever need (`L`) fits below half
/// load, keeping steady-state ingest allocation-free; growth past that
/// rehashes, which is ordinary capacity growth, not steady state.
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

/// A decoder for one source block of `K` symbols of `T` octets.
#[derive(Debug)]
pub struct SourceBlockDecoder {
    k: u32,
    params: Parameters,
    symbol_size: usize,
    /// Accepted-ESI → slab-slot index (see [`EsiIndex`]).
    index: EsiIndex,
    /// Flat accepted-symbol storage, one `T`-byte row per slot.
    slab: Vec<u8>,
    hybrid: Hybrid<Gf8D>,
    values: Matrix<Gf8D>,
    determined: Vec<bool>,
    scratch: [u32; 33],
    rank: Option<usize>,
    decoded: Vec<u8>,
    complete: bool,
}

impl SourceBlockDecoder {
    /// Creates a decoder, eagerly streams the pre-code and padding
    /// constraint rows, and reserves storage for `L` accepted symbols.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid `K` or zero symbol size.
    pub fn new(k: u32, symbol_size: usize) -> Result<Self, ParameterError> {
        if symbol_size == 0 {
            return Err(ParameterError::InvalidGeometry {
                reason: "symbol size must be positive",
            });
        }
        let params = Parameters::for_k(k)?;
        let sym_len = symbol_size;
        let initial: Vec<u32> = (params.w..params.l).collect();
        let mut hybrid =
            Hybrid::<Gf8D>::with_initial_inactive(params.l as usize, sym_len, &initial);
        let zeros = vec![0u8; sym_len];
        constraints::push_precode(&params, sym_len, &mut hybrid, &zeros);
        // Padding symbols: known-zero extended source symbols, one G_ENC
        // row each with zero right-hand side.
        let mut scratch = [0u32; 33];
        for isi in k..params.k_prime {
            constraints::push_symbol_row(&params, isi, &zeros, &mut hybrid, &mut scratch);
        }
        let values = Matrix::<Gf8D>::zeros(params.l as usize, sym_len).map_err(|_| {
            ParameterError::Overflow {
                what: "decoder storage",
            }
        })?;
        let rows_needed = params.l as usize;
        Ok(Self {
            k,
            params,
            symbol_size,
            // Room for every slot the solve can ever need, at half load.
            index: EsiIndex::with_capacity(rows_needed * 2),
            slab: Vec::with_capacity(rows_needed.saturating_mul(sym_len)),
            hybrid,
            values,
            determined: vec![false; params.l as usize],
            scratch,
            rank: None,
            decoded: Vec::new(),
            complete: false,
        })
    }

    /// The block's symbol count `K`.
    #[must_use]
    pub const fn source_symbols(&self) -> u32 {
        self.k
    }

    /// Distinct ESIs accepted so far.
    #[must_use]
    pub fn received(&self) -> usize {
        self.index.count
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
    /// conflicting duplicates are rejected. Once `received >= K` each new
    /// distinct symbol triggers a solve attempt.
    ///
    /// # Errors
    ///
    /// [`DecodeError`] on wrong symbol size or conflicting duplicate data;
    /// [`DecodeError::InconsistentSymbols`] when the system is provably
    /// unsatisfiable.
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
        if let Some(slot) = self.index.find(value) {
            let start = slot as usize * self.symbol_size;
            if &self.slab[start..start + self.symbol_size] == symbol {
                return Ok(self.status());
            }
            return Err(DecodeError::ConflictingSymbol { esi: value });
        }
        let slot = self.index.insert(value);
        self.slab.extend_from_slice(symbol);
        let start = slot as usize * self.symbol_size;
        let isi = esi.to_internal(self.k, self.params.k_prime).get();
        constraints::push_symbol_row(
            &self.params,
            isi,
            &self.slab[start..start + self.symbol_size],
            &mut self.hybrid,
            &mut self.scratch,
        );
        if self.complete {
            return Ok(DecodeStatus::Complete);
        }
        if self.index.count >= self.k as usize {
            self.attempt_solve()
        } else {
            Ok(self.status())
        }
    }

    /// Forces a solve attempt regardless of the received count — including
    /// after completion, where a re-solve re-verifies every retained
    /// equation. A corrupted symbol that rode in after recovery surfaces
    /// here as [`DecodeError::InconsistentSymbols`].
    ///
    /// # Errors
    ///
    /// As [`Self::push`].
    pub fn try_decode(&mut self) -> Result<DecodeStatus, DecodeError> {
        self.attempt_solve()
    }

    /// The current status without solving.
    #[must_use]
    pub fn status(&self) -> DecodeStatus {
        if self.complete {
            DecodeStatus::Complete
        } else {
            DecodeStatus::NeedMoreSymbols {
                received: self.index.count,
                rank: self.rank,
            }
        }
    }

    fn attempt_solve(&mut self) -> Result<DecodeStatus, DecodeError> {
        match self
            .hybrid
            .solve_into(&mut self.values, &mut self.determined)
        {
            Ok(rank) => self.rank = Some(rank),
            Err(_) => return Err(DecodeError::InconsistentSymbols),
        }
        if self.rank != Some(self.params.l as usize) {
            return Ok(DecodeStatus::NeedMoreSymbols {
                received: self.index.count,
                rank: self.rank,
            });
        }
        // Full rank: regenerate every source symbol from the intermediates.
        // Received source symbols were equations of the solved system, so
        // regeneration reproduces them exactly — and their accepted bytes
        // can be copied from the slab instead of re-XORing the support.
        self.decoded.clear();
        self.decoded.resize(self.k as usize * self.symbol_size, 0);
        let mut scratch = [0u32; 33];
        for esi in 0..self.k {
            let start = esi as usize * self.symbol_size;
            let row = &mut self.decoded[start..start + self.symbol_size];
            if let Some(slot) = self.index.find(esi) {
                let src = slot as usize * self.symbol_size;
                row.copy_from_slice(&self.slab[src..src + self.symbol_size]);
                continue;
            }
            let t = tuple(&self.params, esi);
            let support = enc_support(&self.params, &t, &mut scratch);
            let (&first, rest) = support.split_first().expect("Enc support is non-empty");
            row.copy_from_slice(self.values.row(first as usize));
            for &index in rest {
                ops::add_assign::<Gf8D>(row, self.values.row(index as usize));
            }
        }
        self.complete = true;
        Ok(DecodeStatus::Complete)
    }
}
