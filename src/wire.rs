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
//! source symbol may legally omit coding padding octets.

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
    ///
    /// # Errors
    ///
    /// [`WireError::FieldOutOfRange`] if the ESI exceeds 24 bits.
    #[must_use]
    pub fn new(source_block: SourceBlockNumber, esi: EncodingSymbolId) -> Self {
        Self { source_block, esi }
    }

    /// Parses the 4 wire octets.
    ///
    /// # Errors
    ///
    /// [`WireError::Truncated`] on short input; the 24-bit ESI field can
    /// never overflow its domain.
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

/// A view over one packet's symbol payload: `G` consecutive symbols of
/// one source block starting at `payload_id`'s ESI.
#[derive(Debug, Clone, Copy)]
pub struct Packet<'a> {
    payload_id: PayloadId,
    symbol_size: usize,
    symbols: &'a [u8],
}

impl<'a> Packet<'a> {
    /// Wraps a packet body. `symbols` need not be a whole number of
    /// `symbol_size` symbols: the final source symbol of an object may
    /// omit coding padding, so a trailing short symbol is exposed by
    /// [`Packet::symbol`] with a short slice.
    ///
    /// # Errors
    ///
    /// [`WireError::Truncated`] if the body is shorter than one symbol.
    pub fn new(
        payload_id: PayloadId,
        symbol_size: usize,
        symbols: &'a [u8],
    ) -> Result<Self, WireError> {
        if symbols.len() < symbol_size {
            return Err(WireError::Truncated {
                needed: symbol_size,
                got: symbols.len(),
            });
        }
        Ok(Self {
            payload_id,
            symbol_size,
            symbols,
        })
    }

    /// How many whole symbols the packet holds.
    #[must_use]
    pub fn whole_symbols(&self) -> usize {
        self.symbols.len() / self.symbol_size
    }

    /// Whether the packet ends with a short (padding-omitted) final
    /// source symbol.
    #[must_use]
    pub fn has_short_tail(&self) -> bool {
        !self.symbols.is_empty() && !self.symbols.len().is_multiple_of(self.symbol_size)
    }

    /// The `index`-th symbol of the packet with its ESI, or `None` past
    /// the body. The last symbol may be short per §4.4.2.
    #[must_use]
    pub fn symbol(&self, index: usize) -> Option<(EncodingSymbolId, &'a [u8])> {
        if self.symbols.len() <= index * self.symbol_size {
            return None;
        }
        let start = index * self.symbol_size;
        let end = (start + self.symbol_size).min(self.symbols.len());
        let esi = self
            .payload_id
            .esi
            .get()
            .checked_add(index as u32)
            .and_then(EncodingSymbolId::new)?;
        Some((esi, &self.symbols[start..end]))
    }

    /// The packet's payload ID.
    #[must_use]
    pub const fn payload_id(&self) -> PayloadId {
        self.payload_id
    }
}
