//! The systematic source-block encoder (RFC 6330 §§5.3.2–5.3.4).
//!
//! `K` source symbols are padded to `K'`, the `L x L` constraint system is
//! streamed into `gfm::hybrid::Hybrid` with the `P` PI columns `W..L` initially
//! inactive, solved once for the `L` intermediate symbols, and every
//! encoding symbol — systematic or repair — is then a supported XOR of
//! intermediates ([`crate::tuple::enc_support`]), all coefficients one.

use alloc::vec;

use fgf::ops;
use gfm::hybrid::{Hybrid, Solution};

use crate::RfcField;
use crate::constraints;
use crate::error::{EncodeError, ParameterError};
use crate::id::EncodingSymbolId;
use crate::parameters::Parameters;
use crate::tuple::{enc_support, tuple};

/// An encoder for one source block of `K` symbols of `T` octets.
#[derive(Debug)]
pub struct SourceBlockEncoder {
    k: u32,
    params: Parameters,
    symbol_size: usize,
    /// The `K'*T` extended source block: source bytes then zero padding.
    extended: vec::Vec<u8>,
    intermediates: Option<Solution<RfcField>>,
    scratch: [u32; 33],
}

impl SourceBlockEncoder {
    /// Validates and wraps a source block.
    ///
    /// # Errors
    ///
    /// [`ParameterError`] on invalid `K`, zero symbol size, sizing overflow,
    /// or slice length differing from `K * T`.
    pub fn new(k: u32, symbol_size: usize, source: &[u8]) -> Result<Self, ParameterError> {
        if symbol_size == 0 {
            return Err(ParameterError::InvalidGeometry {
                reason: "symbol size must be positive",
            });
        }
        let expected = u64::from(k)
            .checked_mul(symbol_size as u64)
            .ok_or(ParameterError::Overflow { what: "block size" })?;
        if expected != source.len() as u64 {
            return Err(ParameterError::InvalidGeometry {
                reason: "source block must be exactly K*T octets",
            });
        }
        let params = Parameters::for_k(k)?;
        let extended_len = usize::try_from(params.k_prime)
            .ok()
            .and_then(|kp| kp.checked_mul(symbol_size))
            .ok_or(ParameterError::Overflow {
                what: "extended source block",
            })?;
        // Pre-validate solver output matrix geometry before any solver build so
        // oversized 32-bit geometries return a typed error instead of panicking.
        let rows = usize::try_from(params.l).map_err(|_| ParameterError::Overflow {
            what: "encoder storage",
        })?;
        let pitch = symbol_size
            .checked_next_multiple_of(64)
            .ok_or(ParameterError::Overflow {
                what: "encoder storage",
            })?;
        let storage_ok = rows
            .checked_mul(pitch)
            .and_then(|n| n.checked_add(63))
            .is_some_and(|n| isize::try_from(n).is_ok());
        if !storage_ok {
            return Err(ParameterError::Overflow {
                what: "encoder storage",
            });
        }
        let mut extended = vec![0u8; extended_len];
        extended[..source.len()].copy_from_slice(source);
        Ok(Self {
            k,
            params,
            symbol_size,
            extended,
            intermediates: None,
            scratch: [0; 33],
        })
    }

    /// The block's symbol count `K`.
    #[must_use]
    pub const fn source_symbols(&self) -> u32 {
        self.k
    }

    /// Writes the encoding symbol with ID `esi` into `out`.
    ///
    /// Source ESIs (`< K`) return the original source octets (including
    /// any coding padding of the final symbol; packet builders may omit
    /// that tail per RFC 6330 §4.4.2). Repair ESIs produce the systematic
    /// `RaptorQ` repair symbol. Solving happens once, lazily.
    ///
    /// # Errors
    ///
    /// [`EncodeError::WrongBufferSize`] unless `out.len() == T`;
    /// [`EncodeError::InternalInvariant`] if the guaranteed-solvable
    /// source system failed (an implementation defect).
    /// # Panics
    ///
    /// Never: failures are returned as errors.
    pub fn encode_into(
        &mut self,
        esi: EncodingSymbolId,
        out: &mut [u8],
    ) -> Result<(), EncodeError> {
        if out.len() != self.symbol_size {
            return Err(EncodeError::WrongBufferSize {
                expected: self.symbol_size,
                got: out.len(),
            });
        }
        let esi_value = esi.get();
        if esi_value < self.k {
            let start = esi_value as usize * self.symbol_size;
            out.copy_from_slice(&self.extended[start..start + self.symbol_size]);
            return Ok(());
        }
        self.ensure_prepared()?;
        let solution = self.intermediates.as_ref().expect("prepared above");
        let isi = esi.to_internal(self.k, self.params.k_prime).get();
        let t = tuple(&self.params, isi);
        let support = enc_support(&self.params, &t, &mut self.scratch);
        let (&first, rest) = support.split_first().expect("Enc support is non-empty");
        out.copy_from_slice(solution.value(first as usize));
        for &index in rest {
            ops::add_assign::<RfcField>(out, solution.value(index as usize));
        }
        Ok(())
    }

    /// Solves the intermediate symbols if not yet solved.
    fn ensure_prepared(&mut self) -> Result<(), EncodeError> {
        if self.intermediates.is_some() {
            return Ok(());
        }
        let params = self.params;
        let sym_len = self.symbol_size;
        let zeros = vec![0u8; sym_len];
        let initial: vec::Vec<u32> = (params.w..params.l).collect();
        let mut hybrid =
            Hybrid::<RfcField>::with_initial_inactive(params.l as usize, sym_len, &initial);
        constraints::push_precode(&params, sym_len, &mut hybrid, &zeros);
        let mut scratch = [0u32; 33];
        for isi in 0..params.k_prime {
            let start = isi as usize * sym_len;
            constraints::push_symbol_row(
                &params,
                isi,
                &self.extended[start..start + sym_len],
                &mut hybrid,
                &mut scratch,
            );
        }
        let solution = hybrid.solve().map_err(|_| EncodeError::InternalInvariant)?;
        if !solution.is_full_rank() {
            return Err(EncodeError::InternalInvariant);
        }
        self.intermediates = Some(solution);
        Ok(())
    }
}
