//! The object encoder: RFC 6330 §§4.4.1–4.4.2 partitioning made
//! packet-facing.
//!
//! Each source block's symbols are materialized contiguously (gathering
//! sub-symbols when `N > 1`, zero-padding the final symbol's coding
//! tail) and encoded by its own [`SourceBlockEncoder`]. Blocks are
//! independent; callers choose SBNs, ESIs, and packetization.

use alloc::vec;
use alloc::vec::Vec;

use crate::block::SourceBlockEncoder;
use crate::error::{EncodeError, ParameterError};
use crate::id::{EncodingSymbolId, SourceBlockNumber};
use crate::partition::Geometry;

/// An encoder for a whole transfer-length object.
#[derive(Debug)]
pub struct ObjectEncoder {
    geometry: Geometry,
    blocks: Vec<SourceBlockEncoder>,
}

impl ObjectEncoder {
    /// Partitions `object` per the OTI and prepares every block encoder.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid geometry or block counts;
    /// [`EncodeError::InternalInvariant`] propagates only an
    /// implementation defect.
    /// # Panics
    ///
    /// Never: failures are returned as errors.
    pub fn new(geometry: Geometry, object: &[u8]) -> Result<Self, ObjectEncodeError> {
        let oti = geometry.oti();
        if object.len() as u64 != oti.transfer_length() {
            return Err(ObjectEncodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "object must be exactly F octets",
                },
            ));
        }
        let t = usize::from(oti.symbol_size());
        let z = usize::from(oti.source_blocks());
        // An empty object has no blocks and needs no coding.
        if oti.transfer_length() == 0 {
            return Ok(Self {
                geometry,
                blocks: Vec::new(),
            });
        }
        let mut blocks = Vec::with_capacity(z);
        // Cumulative sub-symbol offsets, hoisted out of the per-symbol
        // loops (`geometry_from_object` previously re-summed them per
        // sub-block: O(N^2) per symbol).
        let sub_offsets: Vec<usize> = {
            let mut offsets = Vec::with_capacity(usize::from(oti.sub_blocks()));
            let mut acc = 0;
            for &size in geometry.sub_symbol_sizes() {
                offsets.push(acc);
                acc += size as usize;
            }
            offsets
        };
        // With one sub-block every symbol is contiguous inside the
        // object, so each symbol copies straight into its slab slot —
        // no gather scratch and no second hop. (One whole-block memcpy
        // measured slower than per-symbol copies here: fresh-page
        // faults interleave badly with the large-copy path.)
        let contiguous = oti.sub_blocks() == 1;
        let mut scratch = if contiguous { Vec::new() } else { vec![0u8; t] };
        for sbn in 0..u8::try_from(z).expect("Z fits u8 by OTI validation") {
            let k = geometry.source_block_symbols(sbn) as usize;
            let mut slab = vec![0u8; k * t];
            if contiguous {
                let base = geometry.source_block_offset(sbn) as usize;
                for m in 0..k {
                    let src = base + m * t;
                    let take = t.min(object.len().saturating_sub(src));
                    if take > 0 {
                        slab[m * t..m * t + take].copy_from_slice(&object[src..src + take]);
                    }
                }
            } else {
                for m in 0..k {
                    geometry_from_object(&geometry, object, sbn, m, &sub_offsets, &mut scratch);
                    geometry.scatter_symbol(&mut slab, m as u32, &scratch);
                }
            }
            let encoder = SourceBlockEncoder::new(k as u32, t, &slab)
                .map_err(ObjectEncodeError::Parameter)?;
            blocks.push(encoder);
        }
        Ok(Self { geometry, blocks })
    }

    /// The object geometry.
    #[must_use]
    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// Writes the encoding symbol `esi` of source block `sbn` into `out`.
    ///
    /// # Errors
    ///
    /// [`EncodeError`] as [`crate::SourceBlockEncoder::encode_into`];
    /// `sbn` past the last block is [`EncodeError::InternalInvariant`]-free
    /// and reported as [`ParameterError`] through the object layer.
    pub fn encode_into(
        &mut self,
        sbn: SourceBlockNumber,
        esi: EncodingSymbolId,
        out: &mut [u8],
    ) -> Result<(), EncodeError> {
        let block = self.blocks.get_mut(usize::from(sbn.get())).ok_or(
            EncodeError::InvalidEncodingSymbolId {
                value: u32::from(sbn.get()),
                max: u32::from(self.geometry.oti().source_blocks() - 1),
            },
        )?;
        block.encode_into(esi, out)
    }

    /// The symbol count `K` of source block `sbn`.
    #[must_use]
    pub fn source_block_symbols(&self, sbn: u8) -> u32 {
        self.geometry.source_block_symbols(sbn)
    }
}

/// Gathers symbol `m` of block `sbn` straight from the object bytes,
/// zero-filling the coding tail of the final symbol. `sub_offsets[n]` is
/// the byte offset of sub-block `n`'s sub-symbols within a block (the
/// same for every block and symbol).
fn geometry_from_object(
    geometry: &Geometry,
    object: &[u8],
    sbn: u8,
    m: usize,
    sub_offsets: &[usize],
    symbol: &mut [u8],
) {
    let oti = geometry.oti();
    let k = geometry.source_block_symbols(sbn) as usize;
    let base = geometry.source_block_offset(sbn) as usize;
    let mut written = 0;
    let sub_sizes = geometry.sub_symbol_sizes();
    for (n, &size) in sub_sizes.iter().enumerate() {
        let size = size as usize;
        // Sub-block n starts at base + (offset of earlier sub-blocks)*K
        // and its m-th sub-symbol is at + m*size.
        let sub_start = sub_offsets[n] * k;
        let src = base + sub_start + m * size;
        // Read what the object holds; the final symbol's tail stays zero.
        let take = size.min(object.len().saturating_sub(src));
        if take > 0 {
            symbol[written..written + take].copy_from_slice(&object[src..src + take]);
        }
        written += size;
    }
    debug_assert_eq!(written, usize::from(oti.symbol_size()));
}

/// An object-level construction or encode failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectEncodeError {
    /// Invalid transfer geometry.
    Parameter(ParameterError),
    /// A block-level encode failure.
    Encode(EncodeError),
}

impl core::fmt::Display for ObjectEncodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parameter(e) => write!(f, "{e}"),
            Self::Encode(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ObjectEncodeError {}
