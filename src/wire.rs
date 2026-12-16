//! The 4-octet FEC Payload ID (RFC 6330 §3.2, Figure 1) and multi-symbol
//! packet helpers (§4.4.2).
//!
//! ```text
//! octet 0    SBN, 8-bit
//! octets 1..4 ESI, 24-bit, network order
//! ```
//!
//! A packet carries `G` consecutive symbols of one source block, all
//! source or all repair, starting at the payload ID's ESI; the final
//! source symbol in a source packet may legally omit coding padding octets.

use crate::error::WireError;
use crate::id::{EncodingSymbolId, SourceBlockNumber};

/// The encoded payload-ID width in octets.
pub const PAYLOAD_ID_LEN: usize = 4;

/// One FEC Payload ID: a source block number and first encoding symbol
/// ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayloadId {
    source_block: SourceBlockNumber,
    esi: EncodingSymbolId,
}

impl PayloadId {
    /// Wraps an SBN/ESI pair.
    #[must_use]
    pub const fn new(source_block: SourceBlockNumber, esi: EncodingSymbolId) -> Self {
        Self { source_block, esi }
    }

    /// Parses the 4-octet FEC Payload ID prefix; any trailing octets past byte
    /// 4 are ignored.
    ///
    /// # Errors
    ///
    /// [`WireError::Truncated`] on input shorter than 4 octets; the 24-bit ESI
    /// field can never overflow its domain.
    ///
    /// # Panics
    ///
    /// Never: the expect is on a structurally-guaranteed 24-bit field.
    pub fn parse(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.len() < PAYLOAD_ID_LEN {
            return Err(WireError::Truncated {
                needed: PAYLOAD_ID_LEN,
                got: bytes.len(),
            });
        }
        let esi_value =
            (u32::from(bytes[1]) << 16) | (u32::from(bytes[2]) << 8) | u32::from(bytes[3]);
        Ok(Self {
            source_block: SourceBlockNumber::new(bytes[0]),
            esi: EncodingSymbolId::new(esi_value).expect("24-bit field cannot overflow"),
        })
    }

    /// Serializes into exactly the 4 wire octets.
    pub fn write_to(&self, out: &mut [u8; PAYLOAD_ID_LEN]) {
        out[0] = self.source_block.get();
        let esi = self.esi.get();
        out[1] = (esi >> 16) as u8;
        out[2] = (esi >> 8) as u8;
        out[3] = esi as u8;
    }

    /// The source block number.
    #[must_use]
    pub const fn source_block(&self) -> SourceBlockNumber {
        self.source_block
    }

    /// The first encoding symbol ID of the packet.
    #[must_use]
    pub const fn encoding_symbol_id(&self) -> EncodingSymbolId {
        self.esi
    }
}

/// A view over one packet's symbol payload: `G >= 1` consecutive symbols of
/// one source block starting at `payload_id`'s ESI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    payload_id: PayloadId,
    symbol_size: usize,
    symbols: &'a [u8],
}

impl<'a> Packet<'a> {
    /// Wraps a packet body. `symbols` must be non-empty, and `symbol_size`
    /// must be a valid positive RFC 6330 symbol size (`1..=65535`).
    ///
    /// `symbols` need not be a whole multiple of `symbol_size` (and may be
    /// shorter than `symbol_size` for a single-symbol packet): the final
    /// source symbol of an object may omit coding padding per RFC 6330 §4.4.2,
    /// and a trailing short slice is exposed by [`Packet::symbol`]. Full
    /// geometry-aware validation (source-only vs repair-only and exact
    /// unpadded length) is performed when pushing into
    /// [`crate::ObjectDecoder::push_packet`].
    ///
    /// # Errors
    ///
    /// * [`WireError::FieldOutOfRange`] if `symbol_size` is zero or exceeds
    ///   `u16::MAX`, or if the packet's consecutive ESIs exceed the 24-bit ESI
    ///   domain;
    /// * [`WireError::Truncated`] if `symbols` is empty.
    pub fn new(
        payload_id: PayloadId,
        symbol_size: usize,
        symbols: &'a [u8],
    ) -> Result<Self, WireError> {
        if symbol_size == 0 || symbol_size > usize::from(u16::MAX) {
            return Err(WireError::FieldOutOfRange {
                field: "symbol size T",
                value: symbol_size as u64,
                max: u64::from(u16::MAX),
            });
        }
        if symbols.is_empty() {
            return Err(WireError::Truncated { needed: 1, got: 0 });
        }
        let count = symbols.len().div_ceil(symbol_size);
        let last_esi = u64::from(payload_id.esi.get()) + (count as u64 - 1);
        if last_esi > u64::from(EncodingSymbolId::MAX_VALUE) {
            return Err(WireError::FieldOutOfRange {
                field: "encoding symbol ID",
                value: last_esi,
                max: u64::from(EncodingSymbolId::MAX_VALUE),
            });
        }
        Ok(Self {
            payload_id,
            symbol_size,
            symbols,
        })
    }

    /// The symbol size `T` in octets configured on this packet view.
    #[must_use]
    pub const fn symbol_size(&self) -> usize {
        self.symbol_size
    }

    /// How many whole `T`-octet symbols the packet holds.
    #[must_use]
    pub const fn whole_symbols(&self) -> usize {
        self.symbols.len() / self.symbol_size
    }

    /// Total symbols carried by the packet (`whole_symbols() + usize::from(has_short_tail())`).
    #[must_use]
    pub const fn symbol_count(&self) -> usize {
        self.symbols.len().div_ceil(self.symbol_size)
    }

    /// Whether the packet ends with a short (padding-omitted) trailing symbol.
    #[must_use]
    pub const fn has_short_tail(&self) -> bool {
        !self.symbols.len().is_multiple_of(self.symbol_size)
    }

    /// The `index`-th symbol of the packet with its ESI, or `None` past
    /// the body. The last symbol may be short per §4.4.2.
    #[must_use]
    pub fn symbol(&self, index: usize) -> Option<(EncodingSymbolId, &'a [u8])> {
        let start = index.checked_mul(self.symbol_size)?;
        if start >= self.symbols.len() {
            return None;
        }
        let end = start
            .saturating_add(self.symbol_size)
            .min(self.symbols.len());
        let offset = u32::try_from(index).ok()?;
        let esi = self
            .payload_id
            .esi
            .get()
            .checked_add(offset)
            .and_then(EncodingSymbolId::new)?;
        Some((esi, &self.symbols[start..end]))
    }

    /// Iterates over every `(EncodingSymbolId, &[u8])` carried by the packet
    /// in sequential ESI order.
    #[must_use]
    pub const fn symbols(&self) -> PacketSymbols<'a> {
        PacketSymbols {
            packet: *self,
            index: 0,
            total: self.symbol_count(),
        }
    }

    /// The packet's payload ID.
    #[must_use]
    pub const fn payload_id(&self) -> PayloadId {
        self.payload_id
    }
}

/// Iterator over the symbols of a [`Packet`] in sequential ESI order.
#[derive(Debug, Clone)]
pub struct PacketSymbols<'a> {
    packet: Packet<'a>,
    index: usize,
    total: usize,
}

impl<'a> Iterator for PacketSymbols<'a> {
    type Item = (EncodingSymbolId, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.packet.symbol(self.index)?;
        self.index += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.total.saturating_sub(self.index);
        (rem, Some(rem))
    }
}

impl ExactSizeIterator for PacketSymbols<'_> {}
impl core::iter::FusedIterator for PacketSymbols<'_> {}
