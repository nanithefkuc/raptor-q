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
use crate::oti::Oti;
use crate::oti::ceil_div;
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
    /// `Kt*T - F`: zero octets appended to the last symbol for coding.
    padding: u64,
}

impl Geometry {
    /// Derives the geometry of validated `oti`.
    ///
    /// # Errors
    ///
    /// [`ParameterError::InvalidGeometry`] if any block still exceeds the
    /// maximum supported symbol count (a re-check of what `Oti::new`
    /// validated, kept for direct construction paths).
    pub fn new(oti: Oti) -> Result<Self, ParameterError> {
        let transfer_length = oti.transfer_length();
        let symbol_size = u64::from(oti.symbol_size());
        let kt = ceil_div(transfer_length, symbol_size);
        let blocks = partition(kt, u64::from(oti.source_blocks()));
        if blocks.large > u64::from(MAX_K_PRIME) {
            return Err(ParameterError::InvalidGeometry {
                reason: "a source block exceeds 56403 symbols",
            });
        }
        let units = symbol_size / u64::from(oti.alignment());
        let subs = partition(units, u64::from(oti.sub_blocks()));
        let mut sub_sizes = vec![0u32; oti.sub_blocks() as usize];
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
        }
        // The sub-block units sum to T/Al by construction of Partition,
        // so the octet sizes must close exactly at T.
        debug_assert_eq!(
            sub_sizes.iter().map(|&s| u64::from(s)).sum::<u64>(),
            symbol_size
        );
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
    /// Panics only through the internal block-size bound, which OTI
    /// validation keeps inside `u32`.
    #[must_use]
    pub fn source_block_symbols(&self, sbn: u8) -> u32 {
        debug_assert!(
            u64::from(sbn) < self.blocks.large_count + self.blocks.small_count,
            "source block number out of range"
        );
        let sbn = u64::from(sbn);
        if sbn < self.blocks.large_count {
            u32::try_from(self.blocks.large).expect("block size fits u32 by validation")
        } else {
            u32::try_from(self.blocks.small).expect("block size fits u32 by validation")
        }
    }

    /// The byte offset of source block `sbn` in the object.
    #[must_use]
    pub fn source_block_offset(&self, sbn: u8) -> u64 {
        let sbn = u64::from(sbn);
        let symbol_size = u64::from(self.oti.symbol_size());
        if sbn < self.blocks.large_count {
            sbn * self.blocks.large * symbol_size
        } else {
            self.blocks.large_count * self.blocks.large * symbol_size
                + (sbn - self.blocks.large_count) * self.blocks.small * symbol_size
        }
    }

    /// Coding-only zero padding appended to the last symbol (`Kt*T - F`).
    #[must_use]
    pub const fn padding(&self) -> u64 {
        self.padding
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
        let start = index as usize * t;
        symbol.copy_from_slice(&slab[start..start + t]);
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
        let start = index as usize * t;
        slab[start..start + t].copy_from_slice(symbol);
    }

    /// The sub-symbol size (octets) of each sub-block, in order.
    #[must_use]
    pub fn sub_symbol_sizes(&self) -> &[u32] {
        &self.sub_sizes
    }
}
