//! Source-block and sub-block partitioning (RFC 6330 §4.4.1).
//!
//! `Partition[I,J]` yields `(IL, IS, JL, JS)` by exact integer formulas.
//! The object splits into `Z = ZL + ZS` contiguous blocks (`KL`/`KS`
//! symbols each); each block splits into `N = NL + NS` contiguous
//! sub-blocks whose sub-symbols are `TL*Al`/`TS*Al` octets; the m-th
//! symbol of a block is the concatenation of the m-th sub-symbol of every
//! sub-block — contiguous only when `N = 1`.

use alloc::vec;
use alloc::vec::Vec;

use crate::error::ParameterError;
use crate::id::{EncodingSymbolId, SourceBlockNumber};
use crate::oti::{Oti, ceil_div};
use crate::parameters::MAX_K_PRIME;

/// The `(IL, IS, JL, JS)` partition of `I` into `J` parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Split {
    /// The larger part size, `ceil(I/J)`.
    pub large: u64,
    /// The smaller part size, `floor(I/J)`.
    pub small: u64,
    /// How many parts are large, `I - IS*J`.
    pub large_count: u64,
    /// How many parts are small, `J - JL`.
    pub small_count: u64,
}

/// `Partition[I,J]` with exact integer arithmetic. `j` must be positive.
#[must_use]
pub(crate) fn partition(i: u64, j: u64) -> Split {
    debug_assert!(j > 0);
    let small = i / j;
    Split {
        large: small + u64::from(!i.is_multiple_of(j)),
        small,
        large_count: i - small * j,
        small_count: j - (i - small * j),
    }
}

/// The object geometry derived from validated OTI: block sizes, sub-block
/// sizes, symbol addressing, and the coding padding tail.
#[derive(Debug, Clone)]
pub struct Geometry {
    oti: Oti,
    /// Total symbols in the object, `ceil(F/T)`.
    kt: u64,
    /// `(KL, KS, ZL, ZS)` over symbols.
    blocks: Split,
    /// Sub-symbol size of each sub-block in octets.
    sub_sizes: Vec<u32>,
    /// Cumulative byte offsets of each sub-block's sub-symbols within a symbol.
    sub_offsets: Vec<u32>,
    /// `Kt*T - F`: zero octets appended to the last block for coding.
    padding: u64,
}

impl Geometry {
    /// Derives the geometry of validated `oti`.
    ///
    /// # Errors
    ///
    /// [`ParameterError::InvalidGeometry`] if the OTI geometry violates any
    /// RFC 6330 partitioning bound; [`ParameterError::Overflow`] on sizing
    /// overflow.
    pub fn new(oti: Oti) -> Result<Self, ParameterError> {
        let transfer_length = oti.transfer_length();
        let symbol_size = u64::from(oti.symbol_size());
        let kt = ceil_div(transfer_length, symbol_size);
        let blocks = partition(kt, u64::from(oti.source_blocks()));
        if transfer_length > 0 && blocks.small == 0 {
            return Err(ParameterError::InvalidGeometry {
                reason: "Z must not exceed ceil(F/T)",
            });
        }
        if blocks.large > u64::from(MAX_K_PRIME) {
            return Err(ParameterError::InvalidGeometry {
                reason: "a source block exceeds 56403 symbols",
            });
        }
        let units = symbol_size / u64::from(oti.alignment());
        if u64::from(oti.sub_blocks()) > units {
            return Err(ParameterError::InvalidGeometry {
                reason: "N must not exceed T/Al",
            });
        }
        let subs = partition(units, u64::from(oti.sub_blocks()));
        let n_sub = usize::from(oti.sub_blocks());
        let mut sub_sizes = vec![0u32; n_sub];
        let mut sub_offsets = Vec::with_capacity(n_sub);
        let mut acc = 0u32;
        for (n, size_slot) in sub_sizes.iter_mut().enumerate() {
            let units_n = if (n as u64) < subs.large_count {
                subs.large
            } else {
                subs.small
            };
            let size = u32::try_from(units_n * u64::from(oti.alignment())).map_err(|_| {
                ParameterError::Overflow {
                    what: "sub-symbol size",
                }
            })?;
            *size_slot = size;
            sub_offsets.push(acc);
            acc += size;
        }
        // The sub-block units sum to T/Al by construction of Partition,
        // so the octet sizes must close exactly at T.
        debug_assert_eq!(u64::from(acc), symbol_size);
        let padding = kt
            .checked_mul(symbol_size)
            .and_then(|padded| padded.checked_sub(transfer_length))
            .ok_or(ParameterError::Overflow {
                what: "object padding",
            })?;
        Ok(Self {
            oti,
            kt,
            blocks,
            sub_sizes,
            sub_offsets,
            padding,
        })
    }

    /// The OTI this geometry was derived from.
    #[must_use]
    pub const fn oti(&self) -> Oti {
        self.oti
    }

    /// Total source symbols in the object.
    #[must_use]
    pub const fn total_symbols(&self) -> u64 {
        self.kt
    }

    /// The symbol count `K` of source block `sbn` (`KL` blocks, then `KS`).
    ///
    /// # Panics
    ///
    /// Panics if `sbn >= self.oti().source_blocks()`.
    #[must_use]
    pub fn source_block_symbols(&self, sbn: u8) -> u32 {
        assert!(
            sbn < self.oti.source_blocks(),
            "Geometry::source_block_symbols: sbn {sbn} out of range for Z = {}",
            self.oti.source_blocks()
        );
        let sbn = u64::from(sbn);
        if sbn < self.blocks.large_count {
            self.blocks.large as u32
        } else {
            self.blocks.small as u32
        }
    }

    /// The byte offset of source block `sbn` in the object.
    ///
    /// # Panics
    ///
    /// Panics if `sbn >= self.oti().source_blocks()`.
    #[must_use]
    pub fn source_block_offset(&self, sbn: u8) -> u64 {
        assert!(
            sbn < self.oti.source_blocks(),
            "Geometry::source_block_offset: sbn {sbn} out of range for Z = {}",
            self.oti.source_blocks()
        );
        let sbn = u64::from(sbn);
        let symbol_size = u64::from(self.oti.symbol_size());
        if sbn < self.blocks.large_count {
            sbn * self.blocks.large * symbol_size
        } else {
            self.blocks.large_count * self.blocks.large * symbol_size
                + (sbn - self.blocks.large_count) * self.blocks.small * symbol_size
        }
    }

    /// The byte offset of sub-block `sub_block` within the object for source
    /// block `sbn` (RFC 6330 §4.4.1.2, §4.4.3).
    ///
    /// # Panics
    ///
    /// Panics if `sbn >= self.oti().source_blocks()` or
    /// `sub_block >= self.oti().sub_blocks()`.
    #[must_use]
    pub fn sub_block_offset(&self, sbn: u8, sub_block: u16) -> u64 {
        assert!(
            sub_block < self.oti.sub_blocks(),
            "Geometry::sub_block_offset: sub_block {sub_block} out of range for N = {}",
            self.oti.sub_blocks()
        );
        let base = self.source_block_offset(sbn);
        let k = u64::from(self.source_block_symbols(sbn));
        base + u64::from(self.sub_offsets[usize::from(sub_block)]) * k
    }

    /// Coding-only zero padding appended to the last block (`Kt*T - F`).
    #[must_use]
    pub const fn padding(&self) -> u64 {
        self.padding
    }

    /// The number of unpadded object octets carried by encoding symbol
    /// `(sbn, esi)` under RFC 6330 §4.4.2, or `None` if `sbn >= Z` or `F == 0`.
    ///
    /// Repair symbols (`esi >= K`), symbols in blocks `sbn < Z - 1`, and
    /// symbols of unpadded objects always have length `T`. For a source symbol
    /// in the last source block (`sbn == Z - 1`, `esi < K`) of a padded object,
    /// any coding-padding octets always form a contiguous trailing suffix, and
    /// this returns the exact unpadded prefix length in `1..=T`.
    #[must_use]
    pub fn unpadded_symbol_len(
        &self,
        sbn: SourceBlockNumber,
        esi: EncodingSymbolId,
    ) -> Option<usize> {
        let z = self.oti.source_blocks();
        if sbn.get() >= z || self.oti.transfer_length() == 0 {
            return None;
        }
        let t = usize::from(self.oti.symbol_size());
        let k = self.source_block_symbols(sbn.get());
        if self.padding == 0 || sbn.get() + 1 < z || esi.get() >= k {
            return Some(t);
        }
        let f = self.oti.transfer_length();
        let base = self.source_block_offset(sbn.get());
        let m = u64::from(esi.get());
        let k64 = u64::from(k);
        let mut unpadded = 0usize;
        for (n, &size) in self.sub_sizes.iter().enumerate() {
            let size64 = u64::from(size);
            let src = base + u64::from(self.sub_offsets[n]) * k64 + m * size64;
            let take = size64.min(f.saturating_sub(src)) as usize;
            unpadded += take;
            if take < size as usize {
                break;
            }
        }
        Some(unpadded)
    }

    /// Copies symbol `index` out of a block slab of `K` contiguous
    /// `T`-octet symbols.
    ///
    /// # Panics
    ///
    /// Panics if `symbol.len() != T` or the slot lies outside the slab.
    pub fn gather_symbol(&self, slab: &[u8], index: u32, symbol: &mut [u8]) {
        let t = usize::from(self.oti.symbol_size());
        assert_eq!(symbol.len(), t, "symbol size");
        let start = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_mul(t))
            .expect("Geometry::gather_symbol: slot offset overflow");
        let end = start
            .checked_add(t)
            .expect("Geometry::gather_symbol: slot end overflow");
        symbol.copy_from_slice(&slab[start..end]);
    }

    /// Writes a contiguous `T`-octet symbol into slot `index` of a block
    /// slab of `K` contiguous symbols. The inverse of
    /// [`Geometry::gather_symbol`].
    ///
    /// # Panics
    ///
    /// Panics if `symbol.len() != T` or the slot lies outside the slab.
    pub fn scatter_symbol(&self, slab: &mut [u8], index: u32, symbol: &[u8]) {
        let t = usize::from(self.oti.symbol_size());
        assert_eq!(symbol.len(), t, "symbol size");
        let start = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_mul(t))
            .expect("Geometry::scatter_symbol: slot offset overflow");
        let end = start
            .checked_add(t)
            .expect("Geometry::scatter_symbol: slot end overflow");
        slab[start..end].copy_from_slice(symbol);
    }

    /// The sub-symbol size (octets) of each sub-block, in order.
    #[must_use]
    pub fn sub_symbol_sizes(&self) -> &[u32] {
        &self.sub_sizes
    }

    /// Cumulative byte offsets of each sub-block's sub-symbols within a symbol.
    pub(crate) fn sub_symbol_offsets(&self) -> &[u32] {
        &self.sub_offsets
    }
}
