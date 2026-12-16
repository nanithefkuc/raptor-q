//! Every error variant renders its offending values, and the wrapper
//! error types delegate to the wrapped error's rendering.

use raptor_q::{
    DecodeError, EncodeError, MAX_TRANSFER_LENGTH, ObjectDecodeError, ObjectEncodeError, OtiError,
    ParameterError, WireError,
};

fn rendered<E: core::fmt::Display>(err: &E) -> String {
    err.to_string()
}

#[test]
fn wire_error_display_reports_the_offending_values() {
    let cases: &[(WireError, &[&str])] = &[
        (WireError::Truncated { needed: 12, got: 5 }, &["12", "5"]),
        (WireError::ReservedNotZero { octet: 0x7F }, &["0x7f"]),
        (
            WireError::FieldOutOfRange {
                field: "transfer length F",
                value: MAX_TRANSFER_LENGTH + 1,
                max: MAX_TRANSFER_LENGTH,
            },
            &["transfer length F", "942574504276", "942574504275"],
        ),
    ];
    for (err, values) in cases {
        let text = rendered(err);
        for value in values.iter() {
            assert!(text.contains(value), "{text:?} lacks {value:?}");
        }
    }
}

#[test]
fn parameter_error_display_reports_the_offending_values() {
    let cases: &[(ParameterError, &[&str])] = &[
        (
            ParameterError::UnsupportedK {
                k: 60_000,
                max: 56_403,
            },
            &["60000", "56403"],
        ),
        (
            ParameterError::InvalidGeometry {
                reason: "T must be a multiple of Al",
            },
            &["T must be a multiple of Al"],
        ),
        (
            ParameterError::Overflow { what: "block size" },
            &["block size"],
        ),
        (
            ParameterError::InvalidDerivation {
                reason: "SS*Al exceeds P'",
            },
            &["SS*Al exceeds P'"],
        ),
    ];
    for (err, values) in cases {
        let text = rendered(err);
        for value in values.iter() {
            assert!(text.contains(value), "{text:?} lacks {value:?}");
        }
    }
}

#[test]
fn encode_error_display_reports_the_offending_values() {
    let cases: &[(EncodeError, &[&str])] = &[
        (
            EncodeError::WrongBufferSize {
                expected: 8,
                got: 3,
            },
            &["8", "3"],
        ),
        (
            EncodeError::InvalidEncodingSymbolId {
                value: 1 << 24,
                max: (1 << 24) - 1,
            },
            &["16777216", "16777215"],
        ),
        (EncodeError::InternalInvariant, &[]),
    ];
    for (err, values) in cases {
        let text = rendered(err);
        assert!(!text.is_empty(), "{err:?} renders empty");
        for value in values.iter() {
            assert!(text.contains(value), "{text:?} lacks {value:?}");
        }
    }
}

#[test]
fn decode_error_display_reports_the_offending_values() {
    let cases: &[(DecodeError, &[&str])] = &[
        (
            DecodeError::WrongSymbolSize {
                expected: 4,
                got: 9,
            },
            &["4", "9"],
        ),
        (
            DecodeError::InvalidEncodingSymbolId {
                value: 1 << 24,
                max: (1 << 24) - 1,
            },
            &["16777216", "16777215"],
        ),
        (DecodeError::ConflictingSymbol { esi: 1234 }, &["1234"]),
        (DecodeError::InconsistentSymbols, &[]),
    ];
    for (err, values) in cases {
        let text = rendered(err);
        assert!(!text.is_empty(), "{err:?} renders empty");
        for value in values.iter() {
            assert!(text.contains(value), "{text:?} lacks {value:?}");
        }
    }
}

#[test]
fn wrapper_error_displays_delegate_to_the_wrapped_error() {
    let wire = WireError::ReservedNotZero { octet: 0x2A };
    let parameter = ParameterError::UnsupportedK {
        k: 60_000,
        max: 56_403,
    };

    assert_eq!(rendered(&OtiError::Wire(wire)), rendered(&wire));
    assert_eq!(
        rendered(&OtiError::Parameter(parameter)),
        rendered(&parameter)
    );

    let encode_inner = EncodeError::WrongBufferSize {
        expected: 8,
        got: 3,
    };
    let decode_inner = DecodeError::ConflictingSymbol { esi: 9 };
    let encode_parameter = ParameterError::Overflow { what: "L" };
    let decode_parameter = ParameterError::InvalidGeometry {
        reason: "output must be exactly F octets",
    };

    assert_eq!(
        rendered(&ObjectEncodeError::Parameter(encode_parameter)),
        rendered(&encode_parameter)
    );
    assert_eq!(
        rendered(&ObjectEncodeError::Encode(encode_inner)),
        rendered(&encode_inner)
    );
    assert_eq!(
        rendered(&ObjectDecodeError::Parameter(decode_parameter)),
        rendered(&decode_parameter)
    );
    assert_eq!(
        rendered(&ObjectDecodeError::Decode(decode_inner)),
        rendered(&decode_inner)
    );
}
