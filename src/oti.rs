//! The 12-octet FEC Object Transmission Information
//! (RFC 6330 §3.3, Figure 2 + Figure 3).
//!
//! ```text
//! octets 0..5   F, 40-bit unsigned, network order (erratum 5548 cap)
//! octet  5      reserved, MUST be zero
//! octets 6..8   T, 16-bit unsigned, network order
//! octet  8      Z, 8-bit unsigned
//! octets 9..11  N, 16-bit unsigned, network order
//! octet  11     Al, 8-bit unsigned
//! ```
//!
//! The transfer-length maximum follows erratum 5548: `Z` is an 8-bit
//! *positive* field, so at most 255 blocks exist, and
//! `F <= 255 * 56403 * 65535 = 942_574_504_275` (the RFC's printed
//! `946_270_874_880` used 256).

use crate::error::{ParameterError, WireError};

/// The corrected maximum transfer length (erratum 5548).
pub const MAX_TRANSFER_LENGTH: u64 = 942_574_504_275;

/// The encoded OTI width in octets.
pub const OTI_LEN: usize = 12;

/// Object transmission parameters (the OTI), validated on construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oti {
    transfer_length: u64,
    symbol_size: u16,
    source_blocks: u8,
    sub_blocks: u16,
    alignment: u8,
}

impl Oti {
    /// Validates and wraps the five transport parameters.
    ///
    /// # Errors
    ///
    /// * [`ParameterError::InvalidGeometry`] unless `T`, `Z`, `N`, `Al` are
    ///   positive, `T` is a multiple of `Al`, and
    ///   `ceil(ceil(F/T)/Z) <= 56403`;
    /// * [`WireError::FieldOutOfRange`] if `F` exceeds the corrected
    ///   maximum. (Both error types can occur; parse paths surface
    ///   [`WireError`] first.)
    pub fn new(
        transfer_length: u64,
        symbol_size: u16,
        source_blocks: u8,
        sub_blocks: u16,
        alignment: u8,
    ) -> Result<Self, OtiError> {
        if transfer_length > MAX_TRANSFER_LENGTH {
            return Err(OtiError::Wire(WireError::FieldOutOfRange {
                field: "transfer length F",
                value: transfer_length,
                max: MAX_TRANSFER_LENGTH,
            }));
        }
        if symbol_size == 0 || source_blocks == 0 || sub_blocks == 0 || alignment == 0 {
            return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                reason: "T, Z, N, Al must all be positive",
            }));
        }
        if u32::from(symbol_size) % u32::from(alignment) != 0 {
            return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                reason: "T must be a multiple of Al",
            }));
        }
        let kt = ceil_div(transfer_length, u64::from(symbol_size));
        let per_block = ceil_div(kt, u64::from(source_blocks));
        if per_block > u64::from(crate::parameters::MAX_K_PRIME) {
            return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                reason: "ceil(ceil(F/T)/Z) must be at most 56403",
            }));
        }
        Ok(Self {
            transfer_length,
            symbol_size,
            source_blocks,
            sub_blocks,
            alignment,
        })
    }

    /// The transfer length `F` in octets.
    #[must_use]
    pub const fn transfer_length(&self) -> u64 {
        self.transfer_length
    }

    /// The symbol size `T` in octets.
    #[must_use]
    pub const fn symbol_size(&self) -> u16 {
        self.symbol_size
    }

    /// The number of source blocks `Z`.
    #[must_use]
    pub const fn source_blocks(&self) -> u8 {
        self.source_blocks
    }

    /// The number of sub-blocks `N` per source block.
    #[must_use]
    pub const fn sub_blocks(&self) -> u16 {
        self.sub_blocks
    }

    /// The symbol alignment parameter `Al`.
    #[must_use]
    pub const fn alignment(&self) -> u8 {
        self.alignment
    }

    /// Parses the 12-octet encoded OTI, rejecting a non-zero reserved
    /// octet and every field violation.
    ///
    /// # Errors
    ///
    /// [`OtiError::Wire`] on truncation, reserved-bit, or range violations;
    /// [`OtiError::Parameter`] on geometry violations.
    pub fn parse(bytes: &[u8]) -> Result<Self, OtiError> {
        if bytes.len() < OTI_LEN {
            return Err(OtiError::Wire(WireError::Truncated {
                needed: OTI_LEN,
                got: bytes.len(),
            }));
        }
        let transfer_length = (u64::from(bytes[0]) << 32)
            | (u64::from(bytes[1]) << 24)
            | (u64::from(bytes[2]) << 16)
            | (u64::from(bytes[3]) << 8)
            | u64::from(bytes[4]);
        if bytes[5] != 0 {
            return Err(OtiError::Wire(WireError::ReservedNotZero {
                octet: bytes[5],
            }));
        }
        let symbol_size = u16::from_be_bytes([bytes[6], bytes[7]]);
        let source_blocks = bytes[8];
        let sub_blocks = u16::from_be_bytes([bytes[9], bytes[10]]);
        let alignment = bytes[11];
        Self::new(
            transfer_length,
            symbol_size,
            source_blocks,
            sub_blocks,
            alignment,
        )
    }

    /// Serializes into exactly the 12 wire octets, network order, reserved
    /// octet zero. The inverse of [`Oti::parse`].
    pub fn write_to(&self, out: &mut [u8; OTI_LEN]) {
        out[0] = (self.transfer_length >> 32) as u8;
        out[1] = (self.transfer_length >> 24) as u8;
        out[2] = (self.transfer_length >> 16) as u8;
        out[3] = (self.transfer_length >> 8) as u8;
        out[4] = self.transfer_length as u8;
        out[5] = 0;
        out[6..8].copy_from_slice(&self.symbol_size.to_be_bytes());
        out[8] = self.source_blocks;
        out[9..11].copy_from_slice(&self.sub_blocks.to_be_bytes());
        out[11] = self.alignment;
    }
}

/// An OTI rejection: wire-shape or geometry, in that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtiError {
    /// Malformed wire input.
    Wire(WireError),
    /// Well-formed but unusable parameters.
    Parameter(ParameterError),
}

impl core::fmt::Display for OtiError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Wire(e) => write!(f, "{e}"),
            Self::Parameter(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for OtiError {}

/// Checked ceiling division; the divisor is validated positive by callers.
pub(crate) fn ceil_div(dividend: u64, divisor: u64) -> u64 {
    debug_assert!(divisor > 0);
    dividend / divisor + u64::from(!dividend.is_multiple_of(divisor))
}

/// The RFC 6330 §4.3 recommended derivation of `T`, `Z`, `N` from working
/// memory and payload constraints. Receivers must still accept every
/// valid externally supplied OTI; this helper only chooses one.
///
/// Inputs: `transfer_length` (F), `working_set` (WS, octets decodable in
/// working memory), `max_payload` (P', a multiple of `alignment` (Al)),
/// `alignment` (Al), and `sub_symbol_floor` (SS, the desired lower bound
/// on sub-symbol size is `SS*Al`).
///
/// # Errors
///
/// [`OtiError::Parameter`] when the inputs admit no valid parameters
/// (non-positive where positive is required, or a payload too small for
/// even one sub-symbol).
/// # Panics
///
/// Never: failures are returned as errors.
pub fn derive_oti(
    transfer_length: u64,
    working_set: u64,
    max_payload: u16,
    alignment: u8,
    sub_symbol_floor: u16,
) -> Result<Oti, OtiError> {
    use crate::error::ParameterError;
    use crate::parameters::Parameters;
    let err =
        |reason: &'static str| OtiError::Parameter(ParameterError::InvalidDerivation { reason });
    if transfer_length == 0 {
        // An empty object is representable but derives nothing: the
        // caller encodes it trivially without parameters.
        return Err(err("empty object needs no derivation"));
    }
    if max_payload == 0 || alignment == 0 || sub_symbol_floor == 0 || working_set == 0 {
        return Err(err("WS, P', Al, SS must be positive"));
    }
    let t = u64::from(max_payload);
    let al = u64::from(alignment);
    if !t.is_multiple_of(al) {
        return Err(err("P' must be a multiple of Al"));
    }
    let kt = transfer_length.div_ceil(t);
    let sub = al * u64::from(sub_symbol_floor);
    if t < sub {
        return Err(err("SS*Al exceeds P'"));
    }
    let n_max = usize::try_from(t / sub).expect("bound by u16 inputs");
    if n_max == 0 {
        return Err(err("no sub-block count fits the payload"));
    }
    // KL(n): the maximum K' with K' <= WS / (Al * ceil(T / (Al*n))).
    let kl = |n: u64| -> u64 {
        let per = t.div_ceil(al * n);
        let bound = working_set / (al * per);
        let bound = bound.min(u64::from(u32::MAX));
        u32::try_from(bound)
            .ok()
            .and_then(Parameters::largest_k_prime_at_most)
            .map_or(0, u64::from)
    };
    let kl_max = kl(u64::try_from(n_max).expect("fits"));
    if kl_max == 0 {
        return Err(err("working set too small for any supported K'"));
    }
    let z = kt.div_ceil(kl_max);
    // N: the minimum n in 1..=N_max with ceil(Kt/Z) <= KL(n).
    let mut chosen_n = u64::try_from(n_max).expect("fits");
    for n in 1..=n_max as u64 {
        if kt.div_ceil(z) <= kl(n) {
            chosen_n = n;
            break;
        }
    }
    if kt.div_ceil(z) > kl(chosen_n) {
        return Err(err("no sub-block count satisfies the working set"));
    }
    Oti::new(
        transfer_length,
        max_payload,
        u8::try_from(z).map_err(|_| err("Z exceeds 255"))?,
        u16::try_from(chosen_n).map_err(|_| err("N exceeds 65535"))?,
        alignment,
    )
}
