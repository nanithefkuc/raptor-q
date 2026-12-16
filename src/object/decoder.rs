//! The object decoder: one [`crate::SourceBlockDecoder`] per SBN plus
//! packet ingestion (§4.4.2) and final object reassembly (scatter back to
//! sub-block layout, trim to `F`).
//!
//! `ObjectDecoder` implements RFC 6330 §4.4.3 Strategy 1 (decoding full
//! `T`-octet symbols for all `Z` blocks in working memory). Memory-constrained
//! receivers requiring Strategy 2 (one sub-block at a time bounded by `WS`)
//! can demultiplex sub-symbols using [`Geometry::sub_block_offset`] and
//! [`Geometry::sub_symbol_sizes`] into per-sub-block
//! [`SourceBlockDecoder`] instances.

use alloc::vec;
use alloc::vec::Vec;

use crate::block::{DecodeStatus, SourceBlockDecoder};
use crate::error::{DecodeError, ParameterError, WireError};
use crate::id::{EncodingSymbolId, SourceBlockNumber};
use crate::partition::Geometry;
use crate::wire::Packet;

/// A decoder for a whole transfer-length object.
#[derive(Debug)]
pub struct ObjectDecoder {
    geometry: Geometry,
    blocks: Vec<SourceBlockDecoder>,
    /// Preallocated `T`-byte scratch buffer for zero-alloc padding extension
    /// of short final source symbols in [`Self::push_packet`].
    scratch: Vec<u8>,
}

impl ObjectDecoder {
    /// Creates the per-block decoders for the OTI geometry.
    ///
    /// > **Security (RFC 6330 §6):** Authenticate out-of-band OTI and enforce
    /// > an application-level cap on `transfer_length` before constructing a
    /// > decoder; `ObjectDecoder` reserves working memory proportional to
    /// > `Z * L * T`.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid geometry or block sizing overflow.
    pub fn new(geometry: Geometry) -> Result<Self, ParameterError> {
        let oti = geometry.oti();
        // An empty object has no blocks and needs no coding.
        if oti.transfer_length() == 0 {
            return Ok(Self {
                geometry,
                blocks: Vec::new(),
                scratch: Vec::new(),
            });
        }
        let t = usize::from(oti.symbol_size());
        let mut blocks = Vec::with_capacity(usize::from(oti.source_blocks()));
        for sbn in 0..oti.source_blocks() {
            blocks.push(SourceBlockDecoder::new(
                geometry.source_block_symbols(sbn),
                t,
            )?);
        }
        Ok(Self {
            geometry,
            blocks,
            scratch: vec![0u8; t],
        })
    }

    /// The object geometry.
    #[must_use]
    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// The current decode status of one source block, without solving.
    ///
    /// # Errors
    ///
    /// [`ObjectDecodeError::Parameter`] on an unknown SBN (`sbn >= Z`).
    pub fn block_status(&self, sbn: u8) -> Result<DecodeStatus, ObjectDecodeError> {
        if sbn >= self.geometry.oti().source_blocks() {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                },
            ));
        }
        if self.geometry.oti().transfer_length() == 0 {
            return Ok(DecodeStatus::Complete);
        }
        Ok(self.blocks[usize::from(sbn)].status())
    }

    /// Whether every block is recovered.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.blocks.iter().all(SourceBlockDecoder::is_complete)
    }

    /// Accepts one full `T`-octet encoding symbol for source block `sbn`.
    ///
    /// For RFC 6330 §4.4.2 packets carrying multiple symbols or a short
    /// padding-omitted final source symbol, use [`Self::push_packet`].
    ///
    /// # Errors
    ///
    /// [`ObjectDecodeError::Parameter`] on an unknown SBN or empty object;
    /// [`ObjectDecodeError::Decode`] as [`SourceBlockDecoder::push`].
    pub fn push(
        &mut self,
        sbn: SourceBlockNumber,
        esi: EncodingSymbolId,
        symbol: &[u8],
    ) -> Result<DecodeStatus, ObjectDecodeError> {
        if sbn.get() >= self.geometry.oti().source_blocks() {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                },
            ));
        }
        if self.geometry.oti().transfer_length() == 0 {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                },
            ));
        }
        self.blocks[usize::from(sbn.get())]
            .push(esi, symbol)
            .map_err(ObjectDecodeError::Decode)
    }

    /// Validates and ingests an RFC 6330 §4.4.2 multi-symbol [`Packet`],
    /// including zero-extending a legal padding-omitted final source symbol.
    ///
    /// All packet framing rules are validated atomically before mutating
    /// block state:
    /// * `sbn < Z` and `F > 0`;
    /// * `packet.symbol_size() == T`;
    /// * the packet contains either only source symbols (`ESI + G <= K`) or
    ///   only repair symbols (`ESI >= K`), never both;
    /// * every symbol is `T` octets, except possibly the last symbol of a
    ///   source packet when that symbol carries coding padding, in which case
    ///   its length must be either `T` or the exact unpadded length
    ///   ([`Geometry::unpadded_symbol_len`]).
    ///
    /// # Errors
    ///
    /// * [`ObjectDecodeError::Parameter`] if `sbn >= Z` or `F == 0`;
    /// * [`ObjectDecodeError::Wire`] if the packet violates §4.4.2 framing;
    /// * [`ObjectDecodeError::Decode`] on conflicting or inconsistent symbols.
    ///
    /// # Panics
    ///
    /// Never: every constructed [`Packet`] carries at least one symbol within
    /// the 24-bit ESI domain.
    pub fn push_packet(&mut self, packet: Packet<'_>) -> Result<DecodeStatus, ObjectDecodeError> {
        let payload_id = packet.payload_id();
        let sbn = payload_id.source_block();
        if sbn.get() >= self.geometry.oti().source_blocks() {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                },
            ));
        }
        if self.geometry.oti().transfer_length() == 0 {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                },
            ));
        }
        let t = usize::from(self.geometry.oti().symbol_size());
        if packet.symbol_size() != t {
            return Err(ObjectDecodeError::Wire(WireError::MalformedPacket {
                reason: "packet symbol size differs from OTI T",
            }));
        }
        let k = self.geometry.source_block_symbols(sbn.get());
        let first_esi = payload_id.encoding_symbol_id().get();
        let count = packet.symbol_count();
        let is_source = first_esi < k;
        if is_source && u64::from(first_esi) + count as u64 > u64::from(k) {
            return Err(ObjectDecodeError::Wire(WireError::MalformedPacket {
                reason: "packet mixes source and repair symbols",
            }));
        }
        // Validate the final symbol's length before pushing any symbol.
        let (last_esi, last_bytes) = packet
            .symbol(count - 1)
            .expect("Packet::new guarantees at least one symbol within 24-bit ESI range");
        if last_bytes.len() != t {
            if !is_source {
                return Err(ObjectDecodeError::Wire(WireError::Truncated {
                    needed: t,
                    got: last_bytes.len(),
                }));
            }
            let unpadded = self
                .geometry
                .unpadded_symbol_len(sbn, last_esi)
                .expect("validated sbn < Z and F > 0");
            if last_bytes.len() != unpadded {
                let needed = if last_bytes.len() < unpadded {
                    unpadded
                } else {
                    t
                };
                return Err(ObjectDecodeError::Wire(WireError::Truncated {
                    needed,
                    got: last_bytes.len(),
                }));
            }
        }

        let block = &mut self.blocks[usize::from(sbn.get())];
        let mut status = block.status();
        for (sym_esi, bytes) in packet.symbols() {
            if bytes.len() == t {
                status = block
                    .push(sym_esi, bytes)
                    .map_err(ObjectDecodeError::Decode)?;
            } else {
                self.scratch[..bytes.len()].copy_from_slice(bytes);
                self.scratch[bytes.len()..].fill(0);
                status = block
                    .push(sym_esi, &self.scratch)
                    .map_err(ObjectDecodeError::Decode)?;
            }
        }
        Ok(status)
    }

    /// Writes the recovered object — exactly `F` octets — into `out`,
    /// scattering each block's symbols back to their sub-block offsets.
    ///
    /// # Errors
    ///
    /// * [`ObjectDecodeError::Parameter`] if `out.len() != F`;
    /// * [`ObjectDecodeError::Incomplete`] if any block is not yet recovered.
    pub fn write_object_into(&self, out: &mut [u8]) -> Result<(), ObjectDecodeError> {
        let f = self.geometry.oti().transfer_length();
        if out.len() as u64 != f {
            return Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "output must be exactly F octets",
                },
            ));
        }
        if f == 0 {
            return Ok(());
        }
        let t = usize::from(self.geometry.oti().symbol_size());
        // With one sub-block every block is contiguous in the object:
        // one clipped copy per block replaces the per-symbol scatter.
        if self.geometry.oti().sub_blocks() == 1 {
            for sbn in 0..self.geometry.oti().source_blocks() {
                let block = &self.blocks[usize::from(sbn)];
                let Some(source) = block.source_block() else {
                    return Err(ObjectDecodeError::Incomplete {
                        sbn: SourceBlockNumber::new(sbn),
                    });
                };
                let base =
                    usize::try_from(self.geometry.source_block_offset(sbn)).map_err(|_| {
                        ObjectDecodeError::Parameter(ParameterError::Overflow {
                            what: "source block offset",
                        })
                    })?;
                let take = source.len().min(out.len().saturating_sub(base));
                out[base..base + take].copy_from_slice(&source[..take]);
            }
            return Ok(());
        }
        for sbn in 0..self.geometry.oti().source_blocks() {
            let block = &self.blocks[usize::from(sbn)];
            let Some(source) = block.source_block() else {
                return Err(ObjectDecodeError::Incomplete {
                    sbn: SourceBlockNumber::new(sbn),
                });
            };
            let base = usize::try_from(self.geometry.source_block_offset(sbn)).map_err(|_| {
                ObjectDecodeError::Parameter(ParameterError::Overflow {
                    what: "source block offset",
                })
            })?;
            let k = block.source_symbols() as usize;
            for m in 0..k {
                scatter_to_object(&self.geometry, out, base, k, m, &source[m * t..(m + 1) * t]);
            }
        }
        Ok(())
    }
}

/// Scatters symbol `m` of a block (at `base`, with `k` symbols) into the
/// object buffer at its sub-block offsets, clipped to the transfer length.
fn scatter_to_object(
    geometry: &Geometry,
    out: &mut [u8],
    base: usize,
    k: usize,
    m: usize,
    symbol: &[u8],
) {
    let mut read = 0;
    let sub_sizes = geometry.sub_symbol_sizes();
    let sub_offsets = geometry.sub_symbol_offsets();
    for (n, &size) in sub_sizes.iter().enumerate() {
        let size = size as usize;
        let sub_start = sub_offsets[n] as usize * k;
        let dst = base + sub_start + m * size;
        if dst >= out.len() {
            break;
        }
        let take = size.min(out.len() - dst);
        out[dst..dst + take].copy_from_slice(&symbol[read..read + take]);
        read += size;
    }
}

/// An object-level decode failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ObjectDecodeError {
    /// Malformed wire input or packet framing violation.
    Wire(WireError),
    /// Invalid transfer geometry or out-of-range block number.
    Parameter(ParameterError),
    /// A block-level decode failure.
    Decode(DecodeError),
    /// One or more source blocks have not yet completed recovery.
    Incomplete {
        /// The first source block number that is still incomplete.
        sbn: SourceBlockNumber,
    },
}

impl From<WireError> for ObjectDecodeError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}

impl From<ParameterError> for ObjectDecodeError {
    fn from(error: ParameterError) -> Self {
        Self::Parameter(error)
    }
}

impl From<DecodeError> for ObjectDecodeError {
    fn from(error: DecodeError) -> Self {
        Self::Decode(error)
    }
}

impl core::fmt::Display for ObjectDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Wire(e) => write!(f, "{e}"),
            Self::Parameter(e) => write!(f, "{e}"),
            Self::Decode(e) => write!(f, "{e}"),
            Self::Incomplete { sbn } => {
                write!(f, "source block {} is not yet recovered", sbn.get())
            }
        }
    }
}

impl core::error::Error for ObjectDecodeError {}
