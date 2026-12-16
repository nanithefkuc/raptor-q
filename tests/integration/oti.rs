//! `Oti::new`/`Oti::parse` rejection variants, and the §4.3 parameter
//! derivation against hand-computed expectations.

use raptor_q::{MAX_TRANSFER_LENGTH, OTI_LEN, Oti, OtiError, ParameterError, WireError};

fn valid_oti_bytes(f: u64) -> [u8; OTI_LEN] {
    let oti = Oti::new(f, 16, 2, 3, 4).expect("valid OTI");
    let mut bytes = [0u8; OTI_LEN];
    oti.write_to(&mut bytes);
    bytes
}

#[test]
fn oti_new_reports_exact_rejection_variants() {
    assert_eq!(
        Oti::new(MAX_TRANSFER_LENGTH + 1, 65_535, 255, 1, 1),
        Err(OtiError::Wire(WireError::FieldOutOfRange {
            field: "transfer length F",
            value: MAX_TRANSFER_LENGTH + 1,
            max: MAX_TRANSFER_LENGTH,
        }))
    );
    assert_eq!(
        Oti::new(100, 0, 1, 1, 1),
        Err(OtiError::Parameter(ParameterError::InvalidGeometry {
            reason: "T, Z, N, Al must all be positive",
        }))
    );
    assert_eq!(
        Oti::new(100, 8, 1, 1, 3),
        Err(OtiError::Parameter(ParameterError::InvalidGeometry {
            reason: "T must be a multiple of Al",
        }))
    );
    // ceil(ceil(F/T)/Z) = 60000 > 56403.
    assert_eq!(
        Oti::new(600_000, 8, 1, 1, 8),
        Err(OtiError::Parameter(ParameterError::InvalidGeometry {
            reason: "ceil(ceil(F/T)/Z) must be at most 56403",
        }))
    );
}

#[test]
fn oti_parse_reports_exact_rejection_variants() {
    assert_eq!(
        Oti::parse(&valid_oti_bytes(100_000)[..11]),
        Err(OtiError::Wire(WireError::Truncated {
            needed: OTI_LEN,
            got: 11,
        }))
    );
    let mut reserved = valid_oti_bytes(100_000);
    reserved[5] = 0x2A;
    assert_eq!(
        Oti::parse(&reserved),
        Err(OtiError::Wire(WireError::ReservedNotZero { octet: 0x2A }))
    );
    // The same geometry violations surface through parse, wire errors first.
    let mut bad = valid_oti_bytes(100_000);
    bad[5] = 0;
    bad[6..8].copy_from_slice(&3u16.to_be_bytes()); // T = 3, Al = 4
    assert_eq!(
        Oti::parse(&bad),
        Err(OtiError::Parameter(ParameterError::InvalidGeometry {
            reason: "T must be a multiple of Al",
        }))
    );
}

#[test]
fn oti_field_accessors_report_validated_parameters() {
    let oti = Oti::new(100_000, 1024, 7, 65535, 8).expect("valid OTI");
    assert_eq!(oti.transfer_length(), 100_000);
    assert_eq!(oti.symbol_size(), 1024);
    assert_eq!(oti.source_blocks(), 7);
    assert_eq!(oti.sub_blocks(), 65535);
    assert_eq!(oti.alignment(), 8);
    let mut bytes = [0u8; OTI_LEN];
    oti.write_to(&mut bytes);
    assert_eq!(Oti::parse(&bytes), Ok(oti));
}

#[test]
fn derive_oti_matches_hand_computed_parameters() {
    // F=600, WS=564030, P'=10, Al=1, SS=1: kt=60; KL(n=10)=56403 so Z=1;
    // KL(n=1) = 564030/10 = 56403 >= 60, so N=1.
    let derived = raptor_q::derive_oti(600, 564_030, 10, 1, 1).expect("derives");
    assert_eq!(derived, Oti::new(600, 10, 1, 1, 1).expect("valid"));

    // F=1002, WS=1000, P'=2, Al=1, SS=1: kt=501; KL(n=1)=500 < 501 so n=1
    // fails the working set; KL(n=2)=56403 >= 501, so N=2.
    let derived = raptor_q::derive_oti(1002, 1000, 2, 1, 1).expect("derives");
    assert_eq!(derived, Oti::new(1002, 2, 1, 2, 1).expect("valid"));
}

#[test]
fn derive_oti_reports_exact_rejection_reasons() {
    let rejects = &[
        ((0, 1_000, 16, 1, 1), "empty object needs no derivation"),
        ((100, 0, 16, 1, 1), "WS, P', Al, SS must be positive"),
        ((100, 1_000, 0, 1, 1), "WS, P', Al, SS must be positive"),
        ((100, 1_000, 16, 0, 1), "WS, P', Al, SS must be positive"),
        ((100, 1_000, 16, 1, 0), "WS, P', Al, SS must be positive"),
        ((100, 1_000, 10, 3, 1), "P' must be a multiple of Al"),
        ((100, 1_000, 10, 1, 11), "SS*Al exceeds P'"),
        // WS=50 < Al*ceil(T/(Al*N_max)) = 10*10: no K' at all.
        (
            (1_000, 50, 100, 10, 10),
            "working set too small for any supported K'",
        ),
        // ceil(kt/56403) = 256: Z cannot drop to 255 blocks.
        ((14_382_766, 100_000, 1, 1, 1), "Z exceeds 255"),
    ];
    for &(input, reason) in rejects {
        let (f, ws, p, al, ss) = input;
        assert_eq!(
            raptor_q::derive_oti(f, ws, p, al, ss),
            Err(OtiError::Parameter(ParameterError::InvalidDerivation {
                reason
            })),
            "derive_oti({input:?})"
        );
    }
}
