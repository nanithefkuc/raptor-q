//! The object decoder: one [`crate::SourceBlockDecoder`] per SBN plus
//! final object reassembly (scatter back to sub-block layout, trim to
//! `F`).

use alloc::vec;
use alloc::vec::Vec;

use crate::block::{DecodeStatus, SourceBlockDecoder};
use crate::error::{DecodeError, ParameterError};
use crate::id::{EncodingSymbolId, SourceBlockNumber};
use crate::partition::Geometry;

/// A decoder for a whole transfer-length object.
#[derive(Debug)]
pub struct ObjectDecoder {
    geometry: Geometry,
    blocks: Vec<SourceBlockDecoder>,
}

impl ObjectDecoder {
    /// Creates the per-block decoders for the OTI geometry.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid geometry or block counts.
    pub fn new(geometry: Geometry) -> Result<Self, ParameterError> {
        let oti = geometry.oti();
        // An empty object has no blocks and needs no coding.
        if oti.transfer_length() == 0 {
            return Ok(Self {
                geometry,
                blocks: Vec::new(),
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
        Ok(Self { geometry, blocks })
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
    /// [`ObjectDecodeError::Parameter`] on an unknown SBN.
    pub fn block_status(&self, sbn: u8) -> Result<DecodeStatus, ObjectDecodeError> {
        self.blocks
            .get(usize::from(sbn))
            .map(SourceBlockDecoder::status)
            .ok_or(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                },
            ))
    }

    /// Whether every block is recovered.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.blocks.iter().all(SourceBlockDecoder::is_complete)
    }

    /// Accepts one encoding symbol for source block `sbn`.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on an unknown SBN; [`DecodeError`] as
    /// [`crate::SourceBlockDecoder::push`].
    pub fn push(
        &mut self,
        sbn: SourceBlockNumber,
        esi: EncodingSymbolId,
        symbol: &[u8],
    ) -> Result<DecodeStatus, ObjectDecodeError> {
        let block =
            self.blocks
                .get_mut(usize::from(sbn.get()))
                .ok_or(ObjectDecodeError::Parameter(
                    ParameterError::InvalidGeometry {
                        reason: "source block number out of range",
                    },
                ))?;
        block.push(esi, symbol).map_err(ObjectDecodeError::Decode)
    }

    /// Writes the recovered object — exactly `F` octets — into `out`,
    /// scattering each block's symbols back to their sub-block offsets.
    ///
    /// # Errors
    ///
    /// [`DecodeError`] if recovery is not complete for every block;
    /// [`ParameterError`] if `out` is not `F` octets.
    pub fn write_object_into(&self, out: &mut [u8]) -> Result<(), ObjectDecodeError> {
        let f = self.geometry.oti().transfer_length() as usize;
        if out.len() != f {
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
                    return Err(ObjectDecodeError::Decode(DecodeError::WrongSymbolSize {
                        expected: t,
                        got: 0, // block not yet recovered
                    }));
                };
                let base = self.geometry.source_block_offset(sbn) as usize;
                let take = source.len().min(out.len().saturating_sub(base));
                out[base..base + take].copy_from_slice(&source[..take]);
            }
            return Ok(());
        }
        // Cumulative sub-symbol offsets, hoisted out of the per-symbol
        // scatter (`scatter_to_object` previously re-summed them per
        // sub-block: O(N^2) per symbol).
        let sub_offsets: Vec<usize> = {
            let mut offsets = Vec::with_capacity(usize::from(self.geometry.oti().sub_blocks()));
            let mut acc = 0;
            for &size in self.geometry.sub_symbol_sizes() {
                offsets.push(acc);
                acc += size as usize;
            }
            offsets
        };
        let mut symbol = vec![0u8; t];
        for sbn in 0..self.geometry.oti().source_blocks() {
            let block = &self.blocks[usize::from(sbn)];
            let Some(source) = block.source_block() else {
                return Err(ObjectDecodeError::Decode(DecodeError::WrongSymbolSize {
                    expected: t,
                    got: 0, // block not yet recovered
                }));
            };
            let k = block.source_symbols() as usize;
            for m in 0..k {
                symbol.copy_from_slice(&source[m * t..(m + 1) * t]);
                scatter_to_object(&self.geometry, out, sbn, m, &sub_offsets, &symbol);
            }
        }
        Ok(())
    }
}

/// Scatters symbol `m` of block `sbn` into the object buffer at its
/// sub-block offsets, clipped to the transfer length. `sub_offsets[n]`
/// is the byte offset of sub-block `n`'s sub-symbols within a block.
fn scatter_to_object(
    geometry: &Geometry,
    out: &mut [u8],
    sbn: u8,
    m: usize,
    sub_offsets: &[usize],
    symbol: &[u8],
) {
    let k = geometry.source_block_symbols(sbn) as usize;
    let base = geometry.source_block_offset(sbn) as usize;
    let mut read = 0;
    let sub_sizes = geometry.sub_symbol_sizes();
    for (n, &size) in sub_sizes.iter().enumerate() {
        let size = size as usize;
        let sub_start = sub_offsets[n] * k;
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
pub enum ObjectDecodeError {
    /// Invalid transfer geometry.
    Parameter(ParameterError),
    /// A block-level decode failure.
    Decode(DecodeError),
}

impl core::fmt::Display for ObjectDecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parameter(e) => write!(f, "{e}"),
            Self::Decode(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ObjectDecodeError {}
