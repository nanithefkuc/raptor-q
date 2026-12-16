//! Fail-closed backend tier verification for forced-tier and Intel SDE coverage
//! runs. When `RAPTOR_Q_REQUIRE_TIER` is set, asserts that `fgf` actually
//! resolved the requested tier for the RFC 6330 octet field rather than
//! silently downgrading.

#[cfg(feature = "simd")]
#[test]
fn requested_tier_is_resolved_when_set() {
    use fgf::binary::{Polynomial, RS};
    use fgf::{Backend, FiniteField};

    type RfcField = FiniteField<2, 8, Polynomial<RS>>;

    let Ok(requested) = std::env::var("RAPTOR_Q_REQUIRE_TIER") else {
        return;
    };
    let tier = Backend::from_name(&requested)
        .unwrap_or_else(|| panic!("unknown RAPTOR_Q_REQUIRE_TIER `{requested}`"));

    assert_eq!(
        fgf::backend(),
        tier,
        "fgf host resolves `{}` but `{requested}` was requested",
        fgf::backend().name()
    );
    assert_eq!(
        fgf::backend_for::<RfcField>(),
        tier,
        "RfcField resolves `{}` but `{requested}` was requested",
        fgf::backend_for::<RfcField>().name()
    );
}
