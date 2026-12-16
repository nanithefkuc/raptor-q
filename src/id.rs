//! Domain-separated identifier newtypes and the ESI/ISI translation.
//!
//! RFC 6330 §5.3.1: source ESIs `0..K-1` and their ISIs coincide; the
//! `K'-K` padding symbols have an ISI and no ESI; a repair symbol's ISI is
//! its ESI plus `K'-K`. The translation is checked and lives only here.

use crate::parameters::MAX_K_PRIME;

/// A source block number: 8-bit, blocks numbered consecutively from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceBlockNumber(u8);

impl SourceBlockNumber {
    /// Wraps a raw SBN.
    #[must_use]
    pub const fn new(sbn: u8) -> Self {
        Self(sbn)
    }

    /// The raw 8-bit value.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// An encoding symbol ID: 24-bit unsigned, the packet-facing identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EncodingSymbolId(u32);

impl EncodingSymbolId {
    /// The inclusive maximum value of the 24-bit ESI domain (`2^24 - 1`).
    pub const MAX_VALUE: u32 = (1 << 24) - 1;

    /// Wraps a raw ESI if it fits the 24-bit domain.
    #[must_use]
    pub const fn new(esi: u32) -> Option<Self> {
        if esi <= Self::MAX_VALUE {
            Some(Self(esi))
        } else {
            None
        }
    }

    /// The raw 24-bit value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Translates to the internal symbol ID of an extended source block
    /// with `k` source symbols padded to `k_prime`.
    ///
    /// Source symbols keep their identifier; repair ESI `X` becomes
    /// ISI `X + (k_prime - k)`.
    ///
    /// # Panics
    ///
    /// Panics if `k == 0`, `k > k_prime`, or `k_prime > 56_403`.
    #[must_use]
    pub const fn to_internal(self, k: u32, k_prime: u32) -> InternalSymbolId {
        assert!(k > 0, "EncodingSymbolId::to_internal: k must be positive");
        assert!(
            k <= k_prime,
            "EncodingSymbolId::to_internal: k must not exceed k_prime"
        );
        assert!(
            k_prime <= MAX_K_PRIME,
            "EncodingSymbolId::to_internal: k_prime exceeds 56403"
        );
        if self.0 < k {
            InternalSymbolId(self.0)
        } else {
            InternalSymbolId(self.0 + (k_prime - k))
        }
    }
}

/// An internal symbol ID over the extended source block: ISIs `0..K'-1`
/// cover source and padding symbols, `K'` onwards are repairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InternalSymbolId(u32);

impl InternalSymbolId {
    /// Wraps a raw ISI.
    #[must_use]
    pub const fn new(isi: u32) -> Self {
        Self(isi)
    }

    /// The raw value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}
