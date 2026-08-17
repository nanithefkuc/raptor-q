//! End-to-end differentials against frozen oracle bytes, repair-only
//! recovery, and property round-trips over deterministic loss patterns.

mod fixtures;

use raptor_q::{
    DecodeError, DecodeStatus, EncodingSymbolId, SourceBlockDecoder, SourceBlockEncoder,
};

fn esi(value: u32) -> EncodingSymbolId {
    EncodingSymbolId::new(value).expect("24-bit ESI")
}

/// Deterministic LCG bytes (fixed seed, no `rand`).
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut st = seed | 1;
    (0..len)
        .map(|_| {
            st = st
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (st >> 33) as u8
        })
        .collect()
}

#[test]
fn repair_symbols_match_oracle_bytes() {
    for case in fixtures::END_TO_END {
        let mut encoder =
            SourceBlockEncoder::new(case.k, case.t, case.source).expect("valid block");
        for &(repair_esi, expected) in case.repairs {
            let mut out = vec![0u8; case.t];
            encoder
                .encode_into(esi(repair_esi), &mut out)
                .expect("encode");
            assert_eq!(
                &out, expected,
                "K={} T={} ESI={}",
                case.k, case.t, repair_esi
            );
        }
    }
}

#[test]
fn systematic_symbols_return_original_bytes() {
    for case in fixtures::END_TO_END.iter().step_by(4) {
        let mut encoder =
            SourceBlockEncoder::new(case.k, case.t, case.source).expect("valid block");
        let mut out = vec![0u8; case.t];
        for i in 0..case.k as usize {
            encoder
                .encode_into(esi(i as u32), &mut out)
                .expect("source");
            assert_eq!(&out, &case.source[i * case.t..(i + 1) * case.t], "ESI {i}");
        }
    }
}

#[test]
fn repair_only_symbols_recover_the_block() {
    for case in fixtures::REPAIR_ONLY {
        let mut decoder = SourceBlockDecoder::new(case.k, case.t).expect("valid block");
        let mut final_status = DecodeStatus::NeedMoreSymbols {
            received: 0,
            rank: None,
        };
        for &(repair_esi, bytes) in case.repairs {
            final_status = decoder.push(esi(repair_esi), bytes).expect("consistent");
        }
        assert!(
            matches!(final_status, DecodeStatus::Complete),
            "K={}",
            case.k
        );
        assert_eq!(decoder.source_block(), Some(case.source), "K={}", case.k);
    }
}

#[test]
fn mixed_loss_patterns_recover() {
    let mut rng_state = 0xC0FFEE_u64;
    let mut draw = move |bound: u64| {
        rng_state = rng_state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((rng_state >> 33) % bound) as usize
    };
    for &k in &[1u32, 5, 10, 22, 45, 100, 170] {
        for &t in &[1usize, 4, 16] {
            let source = noise(k as usize * t, 0x5EED_0000 ^ u64::from(k * 31 + t as u32));
            let mut encoder = SourceBlockEncoder::new(k, t, &source).expect("valid block");
            let lost: usize = 1 + draw(u64::from(k));
            let mut decoder = SourceBlockDecoder::new(k, t).expect("valid block");
            let mut out = vec![0u8; t];
            let mut repairs_sent = 0u32;
            for i in 0..k {
                if (i as usize) < k as usize - lost {
                    decoder
                        .push(esi(i), &source[i as usize * t..][..t])
                        .expect("push");
                }
            }
            while !decoder.is_complete() {
                let repair_esi = k + repairs_sent;
                repairs_sent += 1;
                assert!(repairs_sent < 4 * k, "too many repairs needed");
                encoder
                    .encode_into(esi(repair_esi), &mut out)
                    .expect("repair");
                decoder.push(esi(repair_esi), &out).expect("push");
            }
            assert_eq!(decoder.source_block(), Some(&source[..]), "K={k} T={t}");
        }
    }
}

#[test]
fn deficiency_is_status_and_later_symbols_complete() {
    let k = 22;
    let t = 8;
    let source = noise(k as usize * t, 0xBEEF);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
    // All sources lost; only K-2 repairs sent: cannot reach rank L.
    let mut out = vec![0u8; t];
    for i in 0..k - 2 {
        encoder.encode_into(esi(k + i), &mut out).unwrap();
        let status = decoder.push(esi(k + i), &out).unwrap();
        if (k + i) as usize + 1 >= k as usize {
            assert!(
                matches!(status, DecodeStatus::NeedMoreSymbols { .. }),
                "rank-deficient must stay open"
            );
        }
    }
    assert!(!decoder.is_complete());
    // The same instance completes with more repairs.
    for i in (k - 2)..(k + 3) {
        encoder.encode_into(esi(k + i), &mut out).unwrap();
        decoder.push(esi(k + i), &out).unwrap();
    }
    assert!(decoder.is_complete());
    assert_eq!(decoder.source_block(), Some(&source[..]));
}

#[test]
fn duplicate_symbols_are_idempotent_and_conflicts_rejected() {
    let (k, t) = (10u32, 4usize);
    let source = noise(k as usize * t, 0xD1CE);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut out = vec![0u8; t];
    encoder.encode_into(esi(k), &mut out).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
    decoder.push(esi(k), &out).unwrap();
    let before = decoder.received();
    decoder.push(esi(k), &out).unwrap();
    assert_eq!(decoder.received(), before, "identical duplicate ignored");
    let tampered: Vec<u8> = out.iter().map(|b| b ^ 0x5A).collect();
    match decoder.push(esi(k), &tampered) {
        Err(DecodeError::ConflictingSymbol { esi }) => assert_eq!(esi, k),
        other => panic!("expected conflict, got {other:?}"),
    }
}

#[test]
fn corrupted_repair_reports_inconsistency() {
    let (k, t) = (42u32, 4usize);
    let source = noise(k as usize * t, 0xBAAD);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
    let mut out = vec![0u8; t];
    // Recover cleanly from repairs alone.
    let mut esi_value = k;
    while !decoder.is_complete() {
        encoder.encode_into(esi(esi_value), &mut out).unwrap();
        decoder.push(esi(esi_value), &out).unwrap();
        esi_value += 1;
    }
    assert_eq!(decoder.source_block(), Some(&source[..]));
    // A corrupted symbol riding in after recovery: its row is dependent
    // on the now-full-rank basis, so a forced re-solve finds the
    // contradiction. (An *independent* corrupted row would instead poison
    // the output silently — FEC is not authentication.)
    let mut corrupted = out;
    corrupted[0] ^= 0xFF;
    decoder.push(esi(esi_value + 100), &corrupted).unwrap();
    match decoder.try_decode() {
        Err(DecodeError::InconsistentSymbols) => {}
        other => panic!("expected inconsistency, got {other:?}"),
    }
}
#[test]
fn encoder_rejects_bad_geometry() {
    assert!(SourceBlockEncoder::new(0, 4, &[]).is_err());
    assert!(SourceBlockEncoder::new(56_404, 4, &[0; 4]).is_err());
    assert!(SourceBlockEncoder::new(4, 0, &[]).is_err());
    assert!(SourceBlockEncoder::new(4, 4, &[0; 15]).is_err());
    let mut encoder = SourceBlockEncoder::new(4, 4, &[0xAB; 16]).unwrap();
    assert!(matches!(
        encoder.encode_into(esi(0), &mut [0u8; 3]),
        Err(raptor_q::EncodeError::WrongBufferSize { .. })
    ));
}
