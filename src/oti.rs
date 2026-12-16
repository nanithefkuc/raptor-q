//! The 12-octet FEC Object Transmission Information
//! (RFC 6330 §3.3, Figure 2 + Figure 3).
//!
//! ```text
//! Common FEC OTI (8 octets):
//!   octets 0..5   F, 40-bit unsigned, network order (erratum 5548 cap)
//!   octet  5      reserved, MUST be zero
//!   octets 6..8   T, 16-bit unsigned, network order
//!
//! Scheme-Specific FEC OTI (4 octets):
//!   octet  0 (8)  Z, 8-bit unsigned
//!   octets 1..3 (9..11) N, 16-bit unsigned, network order
//!   octet  3 (11) Al, 8-bit unsigned
//! ```
//!
//! The transfer-length maximum follows erratum 5548: `Z` is an 8-bit
//! *positive* field, so at most 255 blocks exist, and
//! `F <= 255 * 56403 * 65535 = 942_574_504_275` (the RFC's printed
//! `946_270_874_880` used 256).

use crate::error::{ParameterError, WireError};

/// The IANA-assigned FEC Encoding ID for the `RaptorQ` Fully-Specified FEC
/// scheme (RFC 6330 §3.3.1, §7).
pub const FEC_ENCODING_ID: u8 = 6;

/// The corrected maximum transfer length (erratum 5548).
pub const MAX_TRANSFER_LENGTH: u64 = 942_574_504_275;

/// The encoded Common FEC OTI width in octets (RFC 6330 §3.3.2).
pub const COMMON_OTI_LEN: usize = 8;

/// The encoded Scheme-Specific FEC OTI width in octets (RFC 6330 §3.3.3).
pub const SCHEME_SPECIFIC_OTI_LEN: usize = 4;

/// The combined encoded OTI width in octets (`COMMON_OTI_LEN + SCHEME_SPECIFIC_OTI_LEN`).
pub const OTI_LEN: usize = COMMON_OTI_LEN + SCHEME_SPECIFIC_OTI_LEN;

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
    /// * [`WireError::FieldOutOfRange`] if `F` exceeds [`MAX_TRANSFER_LENGTH`];
    /// * [`ParameterError::InvalidGeometry`] unless `T`, `Z`, `N`, `Al` are
    ///   positive, `T` is a multiple of `Al`, `N <= T / Al`, and (when
    ///   `F > 0`) `Z <= ceil(F / T)` and `ceil(ceil(F / T) / Z) <= 56403`.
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
        if u32::from(sub_blocks) > u32::from(symbol_size) / u32::from(alignment) {
            return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                reason: "N must not exceed T/Al",
            }));
        }
        if transfer_length > 0 {
            let kt = ceil_div(transfer_length, u64::from(symbol_size));
            if u64::from(source_blocks) > kt {
                return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                    reason: "Z must not exceed ceil(F/T)",
                }));
            }
            let per_block = ceil_div(kt, u64::from(source_blocks));
            if per_block > u64::from(crate::parameters::MAX_K_PRIME) {
                return Err(OtiError::Parameter(ParameterError::InvalidGeometry {
                    reason: "ceil(ceil(F/T)/Z) must be at most 56403",
                }));
            }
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

    /// Parses the 12-octet combined OTI prefix (8-octet Common OTI followed by
    /// 4-octet Scheme-Specific OTI). Any trailing octets past byte 12 are
    /// ignored. Enforces a strict zero check on the RFC 6330 §3.3.2 reserved
    /// octet (`bytes[5]`).
    ///
    /// > **Security (RFC 6330 §6):** Authenticate out-of-band OTI before
    /// > trusting it, and enforce an application-level cap on
    /// > [`Self::transfer_length`] before allocating buffers (`MAX_TRANSFER_LENGTH`
    /// > exceeds 942 GB).
    ///
    /// # Errors
    ///
    /// [`OtiError::Wire`] on truncation, reserved-octet, or range violations;
    /// [`OtiError::Parameter`] on geometry violations.
    pub fn parse(bytes: &[u8]) -> Result<Self, OtiError> {
        if bytes.len() < OTI_LEN {
            return Err(OtiError::Wire(WireError::Truncated {
                needed: OTI_LEN,
                got: bytes.len(),
            }));
        }
        Self::parse_parts(&bytes[..COMMON_OTI_LEN], &bytes[COMMON_OTI_LEN..OTI_LEN])
    }

    /// Parses separate 8-octet Common FEC OTI (§3.3.2) and 4-octet
    /// Scheme-Specific FEC OTI (§3.3.3) prefixes, as carried by protocols that
    /// transport the two RFC 5052 elements in distinct fields. Enforces a
    /// strict zero check on the reserved octet (`common[5]`).
    ///
    /// # Errors
    ///
    /// [`OtiError::Wire`] on truncation, reserved-octet, or range violations;
    /// [`OtiError::Parameter`] on geometry violations.
    pub fn parse_parts(common: &[u8], scheme_specific: &[u8]) -> Result<Self, OtiError> {
        if common.len() < COMMON_OTI_LEN {
            return Err(OtiError::Wire(WireError::Truncated {
                needed: COMMON_OTI_LEN,
                got: common.len(),
            }));
        }
        if scheme_specific.len() < SCHEME_SPECIFIC_OTI_LEN {
            return Err(OtiError::Wire(WireError::Truncated {
                needed: SCHEME_SPECIFIC_OTI_LEN,
                got: scheme_specific.len(),
            }));
        }
        let transfer_length = (u64::from(common[0]) << 32)
            | (u64::from(common[1]) << 24)
            | (u64::from(common[2]) << 16)
            | (u64::from(common[3]) << 8)
            | u64::from(common[4]);
        if common[5] != 0 {
            return Err(OtiError::Wire(WireError::ReservedNotZero {
                octet: common[5],
            }));
        }
        let symbol_size = u16::from_be_bytes([common[6], common[7]]);
        let source_blocks = scheme_specific[0];
        let sub_blocks = u16::from_be_bytes([scheme_specific[1], scheme_specific[2]]);
        let alignment = scheme_specific[3];
        Self::new(
            transfer_length,
            symbol_size,
            source_blocks,
            sub_blocks,
            alignment,
        )
    }

    /// Serializes the 8-octet Common FEC OTI (network order, reserved octet
    /// zero).
    pub fn write_common_to(&self, out: &mut [u8; COMMON_OTI_LEN]) {
        out[0] = (self.transfer_length >> 32) as u8;
        out[1] = (self.transfer_length >> 24) as u8;
        out[2] = (self.transfer_length >> 16) as u8;
        out[3] = (self.transfer_length >> 8) as u8;
        out[4] = self.transfer_length as u8;
        out[5] = 0;
        out[6..8].copy_from_slice(&self.symbol_size.to_be_bytes());
    }

    /// Serializes the 4-octet Scheme-Specific FEC OTI (network order).
    pub fn write_scheme_specific_to(&self, out: &mut [u8; SCHEME_SPECIFIC_OTI_LEN]) {
        out[0] = self.source_blocks;
        out[1..3].copy_from_slice(&self.sub_blocks.to_be_bytes());
        out[3] = self.alignment;
    }

    /// Serializes into exactly the 12 wire octets, network order, reserved
    /// octet zero. The inverse of [`Oti::parse`].
    pub fn write_to(&self, out: &mut [u8; OTI_LEN]) {
        let mut common = [0u8; COMMON_OTI_LEN];
        let mut specific = [0u8; SCHEME_SPECIFIC_OTI_LEN];
        self.write_common_to(&mut common);
        self.write_scheme_specific_to(&mut specific);
        out[..COMMON_OTI_LEN].copy_from_slice(&common);
        out[COMMON_OTI_LEN..].copy_from_slice(&specific);
    }
}

/// An OTI rejection: wire-shape or geometry, in that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OtiError {
    /// Malformed wire input.
    Wire(WireError),
    /// Well-formed but unusable parameters.
    Parameter(ParameterError),
}

impl From<WireError> for OtiError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}

impl From<ParameterError> for OtiError {
    fn from(error: ParameterError) -> Self {
        Self::Parameter(error)
    }
}

impl core::fmt::Display for OtiError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Wire(e) => write!(f, "{e}"),
            Self::Parameter(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for OtiError {}

/// Checked ceiling division; the divisor is validated positive by callers.
pub(crate) fn ceil_div(dividend: u64, divisor: u64) -> u64 {
    debug_assert!(divisor > 0);
    dividend / divisor + u64::from(!dividend.is_multiple_of(divisor))
}

/// The RFC 6330 §4.3 recommended derivation of `T`, `Z`, `N` from working
/// memory and payload constraints. Receivers must still accept every
/// valid externally supplied OTI; this helper only chooses one.
///
/// Inputs: `transfer_length` (`F`), `working_set` (`WS`, octets decodable in
/// working memory — realized when decoding one sub-block at a time per §4.4.3),
/// `max_payload` (`P'`, a multiple of `alignment` (`Al`)), `alignment` (`Al`),
/// and `sub_symbol_floor` (`SS`, the desired lower bound on sub-symbol size is
/// `SS * Al`).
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
    // `t >= sub >= 1` and `t <= u16::MAX`, so `1 <= n_max <= u16::MAX`.
    let n_max = (t / sub) as u16;
    // KL(n): the maximum K' with K' <= WS / (Al * ceil(T / (Al*n))).
    let kl = |n: u16| -> u64 {
        let per = t.div_ceil(al * u64::from(n));
        let bound = (working_set / (al * per)).min(u64::from(u32::MAX)) as u32;
        Parameters::largest_k_prime_at_most(bound).map_or(0, u64::from)
    };
    let kl_max = kl(n_max);
    if kl_max == 0 {
        return Err(err("working set too small for any supported K'"));
    }
    let z = kt.div_ceil(kl_max);
    let z_u8 = u8::try_from(z).map_err(|_| err("Z exceeds 255"))?;
    // N: the minimum n in 1..=N_max with ceil(Kt/Z) <= KL(n).
    // `z = ceil(kt / kl(n_max))` guarantees `ceil(kt / z) <= kl(n_max)`.
    let per_block = kt.div_ceil(z);
    let mut chosen_n = n_max;
    for n in 1..=n_max {
        if per_block <= kl(n) {
            chosen_n = n;
            break;
        }
    }
    Oti::new(transfer_length, max_payload, z_u8, chosen_n, alignment)
}
