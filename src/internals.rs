//! Visibility-only unstable facade exposing RFC 6330 tables, parameter
//! lookup, `Rand`/`Deg`/`Tuple`/`Enc`, and constraint row generators.
//!
//! Nothing in this module carries a `SemVer` stability guarantee. It exists for
//! differential fixtures, fingerprint guards, and benchmarks.

pub use crate::parameters::{MAX_K_PRIME, Parameters, is_prime, smallest_prime_at_least};
pub use crate::rand::rand;
pub use crate::tables::{DEGREE_THRESHOLDS, TABLE_2, V0, V1, V2, V3};
pub use crate::tuple::{Tuple, deg, enc_support, tuple};

/// Constraint-matrix row generators (LDPC and HDPC).
pub mod constraints {
    /// HDPC row generation (`G_HDPC | I_H`).
    pub mod hdpc {
        pub use crate::constraints::hdpc::rows;
    }

    /// LDPC row support generation (`G_LDPC,1 | I_S | G_LDPC,2`).
    pub mod ldpc {
        pub use crate::constraints::ldpc::row_supports;
    }
}
