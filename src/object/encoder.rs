//! The object encoder: RFC 6330 §§4.4.1–4.4.2 partitioning made
//! packet-facing.
//!
//! Each source block's symbols are materialized contiguously (gathering
//! sub-symbols when `N > 1`, zero-padding the final block's coding
//! tail) and encoded by its own [`SourceBlockEncoder`]. Blocks are
//! independent; callers choose SBNs, ESIs, and packetization.

use alloc::vec;
use alloc::vec::Vec;

use gfm::hybrid::HybridPlanScratch;

use crate::RfcField;
use crate::block::SourceBlockEncoder;
use crate::block::encoder::CachedBlockPlan;
use crate::error::{EncodeError, ParameterError};
use crate::id::{EncodingSymbolId, SourceBlockNumber};
use crate::parameters::Parameters;
use crate::partition::Geometry;

/// An encoder for a whole transfer-length object.
#[derive(Debug)]
pub struct ObjectEncoder {
    geometry: Geometry,
    blocks: Vec<SourceBlockEncoder>,
    /// Shared per-`K'` encoding-plan cache for multi-block objects (`Z > 1`):
    /// an object has at most two distinct block sizes (`KL`, `KS`), so at most
    /// two distinct `K'` values. Cleared automatically once every block is
    /// prepared.
    plans: [Option<CachedBlockPlan>; 2],
    plan_scratch: HybridPlanScratch<RfcField>,
    prepared_blocks: usize,
}

impl ObjectEncoder {
    /// Partitions `object` per the OTI and prepares every block encoder.
    ///
    /// # Errors
    ///
    /// [`ObjectEncodeError::Parameter`] on invalid geometry, mismatched object
    /// length, or block sizing overflow.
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
                plans: [None, None],
                plan_scratch: HybridPlanScratch::new(),
                prepared_blocks: 0,
            });
        }
        let mut blocks = Vec::with_capacity(z);
        let contiguous = oti.sub_blocks() == 1;
        for sbn in 0..oti.source_blocks() {
            let k_u32 = geometry.source_block_symbols(sbn);
            let k = k_u32 as usize;
            let params = Parameters::for_k(k_u32).map_err(ObjectEncodeError::Parameter)?;
            let block_len =
                k.checked_mul(t)
                    .ok_or(ObjectEncodeError::Parameter(ParameterError::Overflow {
                        what: "block slab",
                    }))?;
            let base = usize::try_from(geometry.source_block_offset(sbn)).map_err(|_| {
                ObjectEncodeError::Parameter(ParameterError::Overflow {
                    what: "source block offset",
                })
            })?;
            let block_source = if contiguous {
                let take = block_len.min(object.len().saturating_sub(base));
                let mut slab = Vec::with_capacity(block_len);
                if take > 0 {
                    slab.extend_from_slice(&object[base..base + take]);
                }
                slab.resize(block_len, 0);
                slab
            } else {
                let mut slab = vec![0u8; block_len];
                for m in 0..k {
                    geometry_from_object(
                        &geometry,
                        object,
                        base,
                        k,
                        m,
                        &mut slab[m * t..(m + 1) * t],
                    );
                }
                slab
            };
            let encoder = SourceBlockEncoder::from_source(k_u32, t, params, block_source)
                .map_err(ObjectEncodeError::Parameter)?;
            blocks.push(encoder);
        }
        Ok(Self {
            geometry,
            blocks,
            plans: [None, None],
            plan_scratch: HybridPlanScratch::new(),
            prepared_blocks: 0,
        })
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
    /// * [`ObjectEncodeError::Parameter`] if `sbn >= Z` or if the object is
    ///   empty (`F == 0`);
    /// * [`ObjectEncodeError::Encode`] on block-level encoding errors (such as
    ///   [`EncodeError::WrongBufferSize`]).
    ///
    /// # Panics
    ///
    /// Never: solver slots are initialized before mutable access.
    pub fn encode_into(
        &mut self,
        sbn: SourceBlockNumber,
        esi: EncodingSymbolId,
        out: &mut [u8],
    ) -> Result<(), ObjectEncodeError> {
        if sbn.get() >= self.geometry.oti().source_blocks() {
            return Err(ObjectEncodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                },
            ));
        }
        if self.geometry.oti().transfer_length() == 0 {
            return Err(ObjectEncodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                },
            ));
        }
        let sym_len = usize::from(self.geometry.oti().symbol_size());
        if out.len() != sym_len {
            return Err(ObjectEncodeError::Encode(EncodeError::WrongBufferSize {
                expected: sym_len,
                got: out.len(),
            }));
        }
        let idx = usize::from(sbn.get());
        let block_count = self.blocks.len();
        let block = &mut self.blocks[idx];
        // For multi-block objects, share the compiled `EncodingPlan` across all
        // blocks with the same `K'` and reuse `self.plan_scratch`.
        if esi.get() >= block.source_symbols() && !block.is_prepared() && block_count > 1 {
            let params = block.params();
            let slot = if self.plans[0]
                .as_ref()
                .is_some_and(|p| p.k_prime() == params.k_prime)
            {
                0
            } else if self.plans[0].is_none() {
                self.plans[0] = Some(CachedBlockPlan::new(params));
                0
            } else {
                if self.plans[1].is_none() {
                    self.plans[1] = Some(CachedBlockPlan::new(params));
                }
                1
            };
            let plan = self.plans[slot]
                .as_ref()
                .expect("plan slot initialized above");
            block
                .ensure_prepared_with(plan, &mut self.plan_scratch)
                .map_err(ObjectEncodeError::Encode)?;
            self.prepared_blocks += 1;
            if self.prepared_blocks == block_count {
                self.plans = [None, None];
                self.plan_scratch = HybridPlanScratch::new();
            }
        }
        block
            .encode_into(esi, out)
            .map_err(ObjectEncodeError::Encode)
    }

    /// The symbol count `K` of source block `sbn`.
    ///
    /// # Panics
    ///
    /// Panics if `sbn >= self.geometry().oti().source_blocks()`.
    #[must_use]
    pub fn source_block_symbols(&self, sbn: u8) -> u32 {
        self.geometry.source_block_symbols(sbn)
    }
}

/// Gathers symbol `m` of a block (at `base`, with `k` symbols) straight from
/// the object bytes into `symbol`, explicitly zero-filling any coding-padding
/// octets past `object.len()` (RFC 6330 §4.4.1.2).
fn geometry_from_object(
    geometry: &Geometry,
    object: &[u8],
    base: usize,
    k: usize,
    m: usize,
    symbol: &mut [u8],
) {
    let mut written = 0;
    let sub_sizes = geometry.sub_symbol_sizes();
    let sub_offsets = geometry.sub_symbol_offsets();
    for (n, &size) in sub_sizes.iter().enumerate() {
        let size = size as usize;
        // Sub-block n starts at base + sub_offsets[n] * K and its m-th
        // sub-symbol is at + m * size.
        let sub_start = sub_offsets[n] as usize * k;
        let src = base + sub_start + m * size;
        let take = size.min(object.len().saturating_sub(src));
        if take > 0 {
            symbol[written..written + take].copy_from_slice(&object[src..src + take]);
        }
        if take < size {
            symbol[written + take..written + size].fill(0);
        }
        written += size;
    }
    debug_assert_eq!(written, usize::from(geometry.oti().symbol_size()));
}

/// An object-level construction or encode failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ObjectEncodeError {
    /// Invalid transfer geometry or out-of-range block number.
    Parameter(ParameterError),
    /// A block-level encode failure.
    Encode(EncodeError),
}

impl From<ParameterError> for ObjectEncodeError {
    fn from(error: ParameterError) -> Self {
        Self::Parameter(error)
    }
}

impl From<EncodeError> for ObjectEncodeError {
    fn from(error: EncodeError) -> Self {
        Self::Encode(error)
    }
}

impl core::fmt::Display for ObjectEncodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Parameter(e) => write!(f, "{e}"),
            Self::Encode(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for ObjectEncodeError {}
