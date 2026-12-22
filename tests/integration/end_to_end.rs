//! End-to-end differentials against frozen oracle bytes, repair-only
//! recovery, and property round-trips over deterministic loss patterns.

use super::fixtures;

use raptor_q::{
    DecodeError, DecodeStatus, EncodingPlan, EncodingSymbolId, ParameterError, SourceBlockDecoder,
    SourceBlockEncoder,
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
    use core::num::NonZeroU64;
    use wchannel::rng::{Domain, Seed};

    let mut rng = Seed::new(0xC0FFEE).stream(0).rng(Domain::PatternSupport);
    for &k in &[1u32, 5, 10, 22, 45, 100, 170] {
        for &t in &[1usize, 4, 16] {
            let source = noise(k as usize * t, 0x5EED_0000 ^ u64::from(k * 31 + t as u32));
            let mut encoder = SourceBlockEncoder::new(k, t, &source).expect("valid block");
            let lost: usize = 1 + rng.below_u64(NonZeroU64::new(u64::from(k)).unwrap()) as usize;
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
    let received_at_completion = decoder.received();
    assert_eq!(decoder.source_block(), Some(&source[..]));
    // A corrupted symbol riding in after completion is verified directly
    // against the solved intermediates and rejected atomically without
    // growing decoder memory or discarding the recovered source block.
    let mut corrupted = out;
    corrupted[0] ^= 0xFF;
    assert_eq!(
        decoder.push(esi(esi_value + 100), &corrupted),
        Err(DecodeError::InconsistentSymbols)
    );
    assert!(decoder.is_complete());
    assert_eq!(decoder.received(), received_at_completion);
    assert_eq!(decoder.source_block(), Some(&source[..]));
}

#[test]
fn pre_completion_inconsistent_system_reports_error_and_stays_incomplete() {
    let (k, t) = (10u32, 4usize);
    let source = noise(k as usize * t, 0xBAD0);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
    let mut out = vec![0u8; t];
    // Push K-1 valid source symbols, then corrupt a symbol whose equation
    // contradicts the precode + received symbols once enough rows arrive.
    for m in 0..k - 1 {
        encoder.encode_into(esi(m), &mut out).unwrap();
        decoder.push(esi(m), &out).unwrap();
    }
    // For K=10, push the final source symbol plus a corrupted repair symbol
    // via a fresh decoder where K-1 sources + 2 repairs (one corrupted) enter
    // before solve: actually push K-1 sources, then find an inconsistent pair
    // by corrupting a dependent repair before completion.
    let mut dec2 = SourceBlockDecoder::new(1, 4).unwrap();
    let mut enc2 = SourceBlockEncoder::new(1, 4, &[1, 2, 3, 4]).unwrap();
    let mut dep_esi = None;
    for x in 1..20_000u32 {
        enc2.encode_into(esi(x), &mut out).unwrap();
        if out == [0, 0, 0, 0] {
            dep_esi = Some(x);
            break;
        }
    }
    let dep_esi = dep_esi.expect("K=1 admits a row dependent on precode+padding");
    // A row linearly dependent on the homogeneous precode+padding rows must
    // have RHS == 0; feeding non-zero bytes makes the system immediately
    // inconsistent before completion!
    assert_eq!(
        dec2.push(esi(dep_esi), &[0xFF, 0, 0, 0]),
        Err(DecodeError::InconsistentSymbols)
    );
    assert!(!dec2.is_complete());
    assert!(dec2.source_block().is_none());
    // Forced re-solve also reports inconsistency cleanly.
    assert_eq!(dec2.try_decode(), Err(DecodeError::InconsistentSymbols));
    assert!(!dec2.is_complete());
    assert!(dec2.source_block().is_none());
    // Original decoder still completes cleanly with valid final source symbol.
    encoder.encode_into(esi(k - 1), &mut out).unwrap();
    assert_eq!(decoder.push(esi(k - 1), &out), Ok(DecodeStatus::Complete));
    assert_eq!(decoder.source_block(), Some(&source[..]));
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

#[test]
fn decoder_rejects_bad_geometry_and_wrong_symbol_size() {
    assert!(matches!(
        SourceBlockDecoder::new(4, 0),
        Err(ParameterError::InvalidGeometry {
            reason: "symbol size must be positive",
        })
    ));
    let mut decoder = SourceBlockDecoder::new(2, 8).expect("valid decoder");
    assert!(decoder.source_block().is_none(), "nothing recovered yet");
    assert_eq!(
        decoder.push(esi(0), &[0u8; 7]),
        Err(DecodeError::WrongSymbolSize {
            expected: 8,
            got: 7,
        })
    );
}

#[test]
fn post_completion_verifies_new_symbols_with_bounded_memory() {
    let source = noise(2 * 8, 0x5EED);
    let mut encoder = SourceBlockEncoder::new(2, 8, &source).expect("encoder");
    let mut decoder = SourceBlockDecoder::new(2, 8).expect("decoder");
    let mut out = vec![0u8; 8];
    for esi_value in 0..2u32 {
        encoder.encode_into(esi(esi_value), &mut out).unwrap();
        decoder.push(esi(esi_value), &out).unwrap();
    }
    let mut repair_esi = 2u32;
    while !decoder.is_complete() {
        encoder.encode_into(esi(repair_esi), &mut out).unwrap();
        decoder.push(esi(repair_esi), &out).unwrap();
        repair_esi += 1;
    }
    let received_at_completion = decoder.received();
    // Valid new post-completion symbols are verified directly against solved
    // intermediates without growing `received()` or slab storage.
    for extra in repair_esi..repair_esi + 100 {
        encoder.encode_into(esi(extra), &mut out).unwrap();
        assert_eq!(decoder.push(esi(extra), &out), Ok(DecodeStatus::Complete));
    }
    assert_eq!(decoder.received(), received_at_completion);
    // Pre-completion indexed ESIs still detect exact duplicates and conflicts.
    encoder.encode_into(esi(0), &mut out).unwrap();
    assert_eq!(decoder.push(esi(0), &out), Ok(DecodeStatus::Complete));
    let mut flipped = out.clone();
    flipped[0] ^= 0xFF;
    assert_eq!(
        decoder.push(esi(0), &flipped),
        Err(DecodeError::ConflictingSymbol { esi: 0 })
    );
    // A corrupted *new* post-completion ESI is rejected as inconsistent while
    // preserving the already-recovered block.
    encoder
        .encode_into(esi(repair_esi + 500), &mut out)
        .unwrap();
    out[0] ^= 0x55;
    assert_eq!(
        decoder.push(esi(repair_esi + 500), &out),
        Err(DecodeError::InconsistentSymbols)
    );
    assert_eq!(decoder.received(), received_at_completion);
    assert_eq!(decoder.source_block(), Some(source.as_slice()));
}

/// Exercises `EsiIndex::grow()` pre-completion by feeding >32 distinct ESIs
/// whose `Enc` rows are linearly dependent on the precode+padding rows of a
/// `K = 1` (`L = 27`) block, forcing the open-addressed table to double from
/// 64 to 128 slots before completion and verifying lookup across the rehash.
#[test]
fn pre_completion_esi_index_grows_and_rehashes() {
    let source = [0x42u8, 0x13, 0x37, 0x99];
    let mut encoder = SourceBlockEncoder::new(1, 4, &source).expect("encoder");
    let mut decoder = SourceBlockDecoder::new(1, 4).expect("decoder");
    let mut out = [0u8; 4];

    // For K = 1, the 26 homogeneous precode+padding rows have a 1-D kernel
    // spanned by the unique intermediate vector for any non-zero source.
    // Every repair ESI whose encoded output is all zeros lies in that row
    // space and keeps rank == 26 < L == 27.
    let mut dependent = Vec::new();
    for x in 1..40_000u32 {
        encoder.encode_into(esi(x), &mut out).unwrap();
        if out == [0, 0, 0, 0] {
            dependent.push(x);
            if dependent.len() == 40 {
                break;
            }
        }
    }
    assert_eq!(dependent.len(), 40, "expected >=40 dependent ESIs for K=1");
    for &x in &dependent {
        let status = decoder.push(esi(x), &[0, 0, 0, 0]).unwrap();
        assert!(
            matches!(status, DecodeStatus::NeedMoreSymbols { rank: Some(26), .. }),
            "unexpected status for dependent ESI {x}: {status:?}"
        );
    }
    assert_eq!(decoder.received(), 40);
    assert!(!decoder.is_complete());

    // After rehashing (64 -> 128), every earlier ESI still resolves cleanly.
    assert!(matches!(
        decoder.push(esi(dependent[0]), &[0, 0, 0, 0]),
        Ok(DecodeStatus::NeedMoreSymbols { received: 40, .. })
    ));
    assert_eq!(
        decoder.push(esi(dependent[0]), &[1, 0, 0, 0]),
        Err(DecodeError::ConflictingSymbol { esi: dependent[0] })
    );

    // One independent symbol completes the block.
    assert_eq!(decoder.push(esi(0), &source), Ok(DecodeStatus::Complete));
    assert_eq!(decoder.source_block(), Some(&source[..]));
}

#[test]
fn wchannel_packet_loss_reordering_duplication_and_burst_recovery() {
    use raptor_q::{
        Geometry, ObjectDecoder, ObjectEncoder, Oti, Packet, PayloadId, SourceBlockNumber,
    };
    use wchannel::packet::{DeliveryParams, DeliveryQueue, LossModel, PacketGeParams};
    use wchannel::rng::Seed;

    let scenarios: &[(&str, DeliveryParams)] = &[
        (
            "independent_drop_jitter_dup",
            DeliveryParams {
                loss: LossModel::independent(0.25).unwrap(),
                base_delay: 10.0,
                jitter: 8.0,
                dup_prob: 0.20,
                dup_max_extra: 2,
                ..Default::default()
            },
        ),
        (
            "gilbert_elliott_burst",
            DeliveryParams {
                loss: LossModel::gilbert_elliott(PacketGeParams {
                    pi_bad: 0.20,
                    mean_bad_len: 4.0,
                    loss_good: 0.02,
                    loss_bad: 0.85,
                })
                .unwrap(),
                base_delay: 5.0,
                jitter: 4.0,
                dup_prob: 0.10,
                dup_max_extra: 1,
                ..Default::default()
            },
        ),
    ];

    let object = noise(4_113, 0xCA05_E11E);
    let oti = Oti::new(object.len() as u64, 32, 3, 2, 4).unwrap();
    let geo = Geometry::new(oti).unwrap();

    for (idx, (name, params)) in scenarios.iter().enumerate() {
        let mut encoder = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let mut decoder = ObjectDecoder::new(geo.clone()).unwrap();
        let mut queue: DeliveryQueue<Vec<u8>> = DeliveryQueue::new(
            Seed::new(0x5241_5054_4F52_0000 + idx as u64).stream(1),
            *params,
        )
        .unwrap();

        let mut sym = vec![0u8; usize::from(oti.symbol_size())];
        let mut t_send = 0.0f64;
        for sbn in 0..oti.source_blocks() {
            let k = geo.source_block_symbols(sbn);
            let total_to_send = k * 3 + 16;
            for x in 0..total_to_send {
                let sbn_id = SourceBlockNumber::new(sbn);
                let sym_esi = esi(x);
                encoder.encode_into(sbn_id, sym_esi, &mut sym).unwrap();
                let mut wire = Vec::with_capacity(4 + sym.len());
                let mut pid = [0u8; 4];
                PayloadId::new(sbn_id, sym_esi).write_to(&mut pid);
                wire.extend_from_slice(&pid);
                // Omit padding on the final source symbol when padded (RFC 6330 §4.4.2).
                let emit_len = geo.unpadded_symbol_len(sbn_id, sym_esi).unwrap();
                wire.extend_from_slice(&sym[..emit_len]);
                queue.submit(wire, t_send).unwrap();
                t_send += 1.0;
            }
        }

        queue
            .drain_all(|arrival| {
                let raw = arrival.payload.as_slice();
                let pid = PayloadId::parse(raw).unwrap();
                let pkt = Packet::new(pid, usize::from(oti.symbol_size()), &raw[4..]).unwrap();
                decoder.push_packet(pkt).unwrap();
            })
            .unwrap();

        assert!(decoder.is_complete(), "scenario {name} did not complete");
        let mut recovered = vec![0u8; object.len()];
        decoder.write_object_into(&mut recovered).unwrap();
        assert_eq!(recovered, object, "scenario {name} mismatch");
    }
}

/// RFC 6330 §5.8 empirical compliance check using deterministic `wchannel`
/// sparse 24-bit ESI sampling (`O(weight)` storage): checks failure rates at
/// overhead `0`, `1`, and `2`.
#[test]
fn section_5_8_random_esi_overhead_compliance() {
    use wchannel::pattern::PatternSampler;
    use wchannel::rng::Seed;

    let population = u64::from(EncodingSymbolId::MAX_VALUE) + 1;
    let trials = 60usize;
    let t = 4usize;

    for &(k, seed_tag) in &[(10u32, 1u64), (50u32, 2u64), (100u32, 3u64)] {
        let source = noise(k as usize * t, 0x5800 ^ u64::from(k));
        let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
        let mut sampler =
            PatternSampler::new(Seed::new(0x0000_0508_6330_0000 + seed_tag).stream(u64::from(k)));

        let mut fail_0 = 0usize;
        let mut fail_1 = 0usize;
        let mut fail_2 = 0usize;
        let mut sym = vec![0u8; t];
        let mut chosen = vec![0u64; k as usize + 2];

        for _ in 0..trials {
            sampler.sparse_support_into(population, &mut chosen);
            let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
            for &x in &chosen[..k as usize] {
                encoder.encode_into(esi(x as u32), &mut sym).unwrap();
                decoder.push(esi(x as u32), &sym).unwrap();
            }
            if !decoder.is_complete() {
                fail_0 += 1;
                encoder
                    .encode_into(esi(chosen[k as usize] as u32), &mut sym)
                    .unwrap();
                decoder.push(esi(chosen[k as usize] as u32), &sym).unwrap();
                if !decoder.is_complete() {
                    fail_1 += 1;
                    encoder
                        .encode_into(esi(chosen[k as usize + 1] as u32), &mut sym)
                        .unwrap();
                    decoder
                        .push(esi(chosen[k as usize + 1] as u32), &sym)
                        .unwrap();
                    if !decoder.is_complete() {
                        fail_2 += 1;
                    }
                }
            }
            if decoder.is_complete() {
                assert_eq!(decoder.source_block(), Some(&source[..]));
            }
        }

        // RFC 6330 §5.8 targets: P(fail | K) <= 1e-2, P(fail | K+1) <= 1e-4,
        // P(fail | K+2) <= 1e-6. Over 60 deterministic trials we allow small
        // sampling slack at +0 and require zero failures at +2.
        assert!(
            fail_0 <= 4,
            "K={k}: too many +0 failures ({fail_0}/{trials})"
        );
        assert!(
            fail_1 <= 1,
            "K={k}: too many +1 failures ({fail_1}/{trials})"
        );
        assert_eq!(
            fail_2, 0,
            "K={k}: unexpected +2 failure ({fail_2}/{trials})"
        );
    }
}

/// Bidirectional wire-level interoperability tests against `cberner/raptorq`.
#[cfg(not(target_family = "wasm"))]
#[test]
fn cross_interop_matches_raptorq_crate_bidirectionally() {
    use raptor_q::{
        Geometry, OTI_LEN, ObjectDecoder, ObjectEncoder, Oti, PAYLOAD_ID_LEN, Packet, PayloadId,
        SourceBlockNumber,
    };

    // 1. OTI and PayloadId wire serialization parity.
    let oti_cases: &[(u64, u16, u8, u16, u8)] = &[
        (1000, 16, 1, 1, 1),
        (1001, 16, 1, 1, 1),
        (500, 16, 3, 1, 4),
        (13, 8, 1, 2, 4),
        (9, 8, 1, 2, 4),
        (505, 10, 7, 3, 1),
        (999, 24, 3, 4, 4),
    ];

    for &(f, t, z, n, al) in oti_cases {
        let our_oti = Oti::new(f, t, z, n, al).unwrap();
        let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t, z, n, al);
        let mut our_bytes = [0u8; OTI_LEN];
        our_oti.write_to(&mut our_bytes);
        assert_eq!(
            our_bytes,
            ref_oti.serialize(),
            "OTI wire mismatch ({f},{t},{z},{n},{al})"
        );

        let object = noise(f as usize, 0x1A7E_0000 ^ f ^ u64::from(n));
        let geo = Geometry::new(our_oti).unwrap();
        let mut our_enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let ref_enc = raptorq::Encoder::new(&object, ref_oti);

        // 1a. Verify PayloadId bytes and exact byte-for-byte source + repair
        //     equality, AND cross-decode in both directions.
        let mut ref_dec = raptorq::Decoder::new(ref_oti);
        let mut our_dec = ObjectDecoder::new(geo.clone()).unwrap();
        let mut sym = vec![0u8; usize::from(t)];

        for (sbn_idx, ref_block_enc) in ref_enc.get_block_encoders().iter().enumerate() {
            let sbn = sbn_idx as u8;
            let k = geo.source_block_symbols(sbn);

            // Check PayloadId serialization and repair symbol byte equality.
            let ref_sources = ref_block_enc.source_packets();
            let ref_repairs = ref_block_enc.repair_packets(0, k + 4);
            assert_eq!(ref_sources.len(), k as usize);

            // Note: raptorq 2.0.2 pads source blocks before sub-block gather.
            // Check exact symbol match for source symbols and repairs.
            for pkt in &ref_sources {
                let mut our_pid = [0u8; PAYLOAD_ID_LEN];
                PayloadId::new(
                    SourceBlockNumber::new(pkt.payload_id().source_block_number()),
                    esi(pkt.payload_id().encoding_symbol_id()),
                )
                .write_to(&mut our_pid);
                assert_eq!(our_pid, pkt.payload_id().serialize());

                our_enc
                    .encode_into(
                        SourceBlockNumber::new(sbn),
                        esi(pkt.payload_id().encoding_symbol_id()),
                        &mut sym,
                    )
                    .unwrap();
                assert_eq!(
                    sym.as_slice(),
                    pkt.data(),
                    "source mismatch f={f} t={t} z={z} n={n} al={al} sbn={sbn} esi={}",
                    pkt.payload_id().encoding_symbol_id()
                );
            }

            // Direction A: raptorq repairs -> our ObjectDecoder::push_packet
            // (repair-only recovery proves algebraic equivalence!).
            for pkt in &ref_repairs {
                let raw = pkt.serialize();
                let pid = PayloadId::parse(&raw).unwrap();
                let our_pkt = Packet::new(pid, usize::from(t), &raw[4..]).unwrap();
                our_dec.push_packet(our_pkt).unwrap();

                our_enc
                    .encode_into(pid.source_block(), pid.encoding_symbol_id(), &mut sym)
                    .unwrap();
                assert_eq!(
                    sym.as_slice(),
                    pkt.data(),
                    "repair mismatch f={f} t={t} z={z} n={n} al={al} sbn={sbn} esi={}",
                    pid.encoding_symbol_id().get()
                );
            }

            // Direction B: our repairs -> raptorq::Decoder
            for r in 0..(k + 4) {
                let repair_esi = k + r;
                our_enc
                    .encode_into(SourceBlockNumber::new(sbn), esi(repair_esi), &mut sym)
                    .unwrap();
                let ref_pkt = raptorq::EncodingPacket::new(
                    raptorq::PayloadId::new(sbn, repair_esi),
                    sym.clone(),
                );
                let _ = ref_dec.decode(ref_pkt);
            }
        }

        assert!(our_dec.is_complete());
        let mut our_out = vec![0u8; f as usize];
        our_dec.write_object_into(&mut our_out).unwrap();
        assert_eq!(
            our_out, object,
            "raptorq -> raptor-q decode mismatch ({f},{t},{z},{n},{al})"
        );
        assert_eq!(
            ref_dec.get_result().as_deref(),
            Some(object.as_slice()),
            "raptor-q -> raptorq decode mismatch ({f},{t},{z},{n},{al})"
        );
    }

    // 2. High-ESI & larger-K repair parity (K = 1, 10, 11, 100, 1000).
    for &k in &[1u32, 10, 11, 100, 1000] {
        let t = 8u16;
        let f = u64::from(k) * u64::from(t);
        let object = noise(f as usize, 0x9999_0000 ^ u64::from(k));
        let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t, 1, 1, 1);
        let ref_enc = raptorq::Encoder::new(&object, ref_oti);
        let mut our_enc = SourceBlockEncoder::new(k, usize::from(t), &object).unwrap();
        let mut sym = vec![0u8; usize::from(t)];

        // Test both low repair offsets and high 24-bit repair ESIs near 0xFF_F000.
        for &offset in &[0u32, 1, 7, 0x00FF_E000 - k] {
            let ref_pkts = ref_enc.get_block_encoders()[0].repair_packets(offset, 2);
            for pkt in ref_pkts {
                let id = pkt.payload_id().encoding_symbol_id();
                our_enc.encode_into(esi(id), &mut sym).unwrap();
                assert_eq!(sym.as_slice(), pkt.data(), "K={k} high-ESI={id}");
            }
        }
    }
}

#[test]
fn block_encoder_reports_its_symbol_count() {
    let encoder = SourceBlockEncoder::new(2, 8, &[0u8; 16]).expect("encoder");
    assert_eq!(encoder.source_symbols(), 2);
}

#[test]
fn systematic_fast_path_and_post_completion_transitions_stay_sound() {
    let (k, t) = (16u32, 8usize);
    let source = noise(k as usize * t, 0xFA57_0001);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut repair = vec![0u8; t];

    // 1. Out-of-order lossless systematic completion without solver materialization.
    let mut dec = SourceBlockDecoder::new(k, t).unwrap();
    for m in (0..k).rev() {
        let status = dec.push(esi(m), &source[m as usize * t..][..t]).unwrap();
        if m == 0 {
            assert_eq!(status, DecodeStatus::Complete);
        } else {
            assert!(matches!(status, DecodeStatus::NeedMoreSymbols { .. }));
        }
    }
    assert!(dec.is_complete());
    assert_eq!(dec.received(), k as usize);
    assert_eq!(dec.source_block(), Some(source.as_slice()));
    // Duplicate and conflict on source ESIs after 0%-loss shortcut.
    assert_eq!(
        dec.push(esi(3), &source[3 * t..][..t]),
        Ok(DecodeStatus::Complete)
    );
    let mut tampered_src = source[3 * t..][..t].to_vec();
    tampered_src[0] ^= 0xFF;
    assert_eq!(
        dec.push(esi(3), &tampered_src),
        Err(DecodeError::ConflictingSymbol { esi: 3 })
    );
    // try_decode() on 0%-loss shortcut returns Complete directly.
    assert_eq!(dec.try_decode(), Ok(DecodeStatus::Complete));
    // Post-completion repair arrival triggers lazy intermediate solve and verifies.
    encoder.encode_into(esi(k + 5), &mut repair).unwrap();
    assert_eq!(dec.push(esi(k + 5), &repair), Ok(DecodeStatus::Complete));
    let mut bad_repair = repair.clone();
    bad_repair[0] ^= 0x5A;
    assert_eq!(
        dec.push(esi(k + 6), &bad_repair),
        Err(DecodeError::InconsistentSymbols)
    );
    assert!(dec.is_complete());
    assert_eq!(dec.source_block(), Some(source.as_slice()));
    assert_eq!(dec.try_decode(), Ok(DecodeStatus::Complete));

    // 2. Repair-only completion followed by late (unseen) source symbol arrival.
    let mut dec2 = SourceBlockDecoder::new(k, t).unwrap();
    let mut r = k;
    while !dec2.is_complete() {
        encoder.encode_into(esi(r), &mut repair).unwrap();
        dec2.push(esi(r), &repair).unwrap();
        r += 1;
    }
    let count_before = dec2.received();
    assert_eq!(dec2.push(esi(0), &source[..t]), Ok(DecodeStatus::Complete));
    assert_eq!(dec2.received(), count_before);
    let mut bad_src0 = source[..t].to_vec();
    bad_src0[0] ^= 0xAA;
    assert_eq!(
        dec2.push(esi(0), &bad_src0),
        Err(DecodeError::InconsistentSymbols)
    );
    assert_eq!(dec2.source_block(), Some(source.as_slice()));

    // 3. Partial sources + try_decode() materializes solver and computes rank,
    //    then final source symbol completes.
    let mut dec3 = SourceBlockDecoder::new(k, t).unwrap();
    for m in 0..k - 1 {
        dec3.push(esi(m), &source[m as usize * t..][..t]).unwrap();
    }
    assert!(matches!(
        dec3.try_decode().unwrap(),
        DecodeStatus::NeedMoreSymbols {
            received: 15,
            rank: Some(_)
        }
    ));
    assert_eq!(
        dec3.push(esi(k - 1), &source[(k - 1) as usize * t..][..t]),
        Ok(DecodeStatus::Complete)
    );
    assert_eq!(dec3.source_block(), Some(source.as_slice()));

    // 4. Once a repair symbol has entered, arriving source symbols must not
    //    bypass the solver: here 15 sources + 1 corrupted independent repair
    //    reach full rank on symbol 16 (poisoned solution), so the 16th true
    //    source symbol immediately contradicts the solved block instead of
    //    taking a 0%-loss shortcut.
    let mut dec4 = SourceBlockDecoder::new(k, t).unwrap();
    for m in 0..k - 2 {
        dec4.push(esi(m), &source[m as usize * t..][..t]).unwrap();
    }
    encoder.encode_into(esi(k), &mut repair).unwrap();
    repair[0] ^= 0xFF;
    dec4.push(esi(k), &repair).unwrap();
    dec4.push(esi(k - 2), &source[(k - 2) as usize * t..][..t])
        .unwrap();
    assert_eq!(
        dec4.push(esi(k - 1), &source[(k - 1) as usize * t..][..t]),
        Err(DecodeError::InconsistentSymbols)
    );
    assert_ne!(dec4.source_block(), Some(source.as_slice()));
}

#[test]
fn multiblock_object_encoder_reuses_solver_across_same_and_different_k_prime() {
    use raptor_q::{DecodeStatus, Geometry, ObjectDecoder, ObjectEncoder, Oti, SourceBlockNumber};

    // Case A: Kt = 63, Z = 4 => KL = 16 (K'=18) for blocks 0..3 and KS = 15 (K'=18)
    // for block 3: exercises shared-K' padding handling in `CachedBlockPlan`!
    // Case B: Kt = 41, Z = 4 => KL = 11 (K'=12) for block 0 and KS = 10 (K'=10)
    // for blocks 1..4: exercises both plan slots!
    // Case C: Kt = 397, Z = 4 => KL = 100 (K'=101) for block 0 and KS = 99 (K'=101)
    // for blocks 1..4: larger mixed KL/KS blocks sharing K'!
    for &(f, t, z) in &[
        (63 * 16u64, 16u16, 4u8),
        (41 * 16u64, 16u16, 4u8),
        (397 * 16u64, 16u16, 4u8),
    ] {
        let object = noise(f as usize, 0x5017 ^ f);
        let geo = Geometry::new(Oti::new(f, t, z, 1, 1).unwrap()).unwrap();
        let mut obj_enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let mut obj_dec = ObjectDecoder::new(geo.clone()).unwrap();
        let mut obj_out = vec![0u8; usize::from(t)];
        let mut blk_out = vec![0u8; usize::from(t)];

        for sbn in 0..z {
            let k = geo.source_block_symbols(sbn);
            let off = geo.source_block_offset(sbn) as usize;
            let mut solo = SourceBlockEncoder::new(
                k,
                usize::from(t),
                &object[off..off + k as usize * usize::from(t)],
            )
            .unwrap();
            for repair_esi in k..k + 5 {
                obj_enc
                    .encode_into(SourceBlockNumber::new(sbn), esi(repair_esi), &mut obj_out)
                    .unwrap();
                solo.encode_into(esi(repair_esi), &mut blk_out).unwrap();
                assert_eq!(obj_out, blk_out, "f={f} z={z} sbn={sbn} esi={repair_esi}");
            }
            // Drop the first two source symbols of each block and recover via repairs.
            for m in 2..k {
                obj_enc
                    .encode_into(SourceBlockNumber::new(sbn), esi(m), &mut obj_out)
                    .unwrap();
                obj_dec
                    .push(SourceBlockNumber::new(sbn), esi(m), &obj_out)
                    .unwrap();
            }
            let mut repair_esi = k;
            while obj_dec.block_status(sbn).unwrap() != DecodeStatus::Complete {
                obj_enc
                    .encode_into(SourceBlockNumber::new(sbn), esi(repair_esi), &mut obj_out)
                    .unwrap();
                obj_dec
                    .push(SourceBlockNumber::new(sbn), esi(repair_esi), &obj_out)
                    .unwrap();
                repair_esi += 1;
            }
        }
        assert!(obj_dec.is_complete());
        let mut recovered = vec![0u8; f as usize];
        obj_dec.write_object_into(&mut recovered).unwrap();
        assert_eq!(recovered, object, "f={f} z={z} decode mismatch");
    }

    // Case D: Sub-blocked (N > 1) padded multi-block object with mixed KL/KS sharing K'.
    let f = 403 * 16 - 5;
    let (t, z, n, al) = (16u16, 4u8, 2u16, 4u8);
    let object = noise(f as usize, 0x5018);
    let geo = Geometry::new(Oti::new(f, t, z, n, al).unwrap()).unwrap();
    let mut obj_enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
    let mut obj_dec = ObjectDecoder::new(geo.clone()).unwrap();
    let mut sym = vec![0u8; usize::from(t)];
    for sbn in 0..z {
        let k = geo.source_block_symbols(sbn);
        for m in 1..k {
            obj_enc
                .encode_into(SourceBlockNumber::new(sbn), esi(m), &mut sym)
                .unwrap();
            obj_dec
                .push(SourceBlockNumber::new(sbn), esi(m), &sym)
                .unwrap();
        }
        let mut repair_esi = k;
        while obj_dec.block_status(sbn).unwrap() != DecodeStatus::Complete {
            obj_enc
                .encode_into(SourceBlockNumber::new(sbn), esi(repair_esi), &mut sym)
                .unwrap();
            obj_dec
                .push(SourceBlockNumber::new(sbn), esi(repair_esi), &sym)
                .unwrap();
            repair_esi += 1;
        }
    }
    let mut recovered = vec![0u8; f as usize];
    obj_dec.write_object_into(&mut recovered).unwrap();
    assert_eq!(recovered, object);
}

#[test]
fn encoding_plan_validates_k_and_exposes_metadata_and_traits() {
    fn assert_send_sync_debug<T: core::fmt::Debug + Send + Sync>() {}
    assert_send_sync_debug::<EncodingPlan>();

    assert_eq!(
        EncodingPlan::new(0).unwrap_err(),
        ParameterError::UnsupportedK { k: 0, max: 56_403 }
    );
    assert_eq!(
        EncodingPlan::new(56_404).unwrap_err(),
        ParameterError::UnsupportedK {
            k: 56_404,
            max: 56_403,
        }
    );

    for &(k, expected_k_prime) in &[(1u32, 10u32), (7, 10), (10, 10), (100, 101), (101, 101)] {
        let plan = EncodingPlan::new(k).unwrap();
        assert_eq!(plan.source_symbols(), k);
        assert_eq!(plan.extended_symbols(), expected_k_prime);
        assert!(format!("{plan:?}").contains("EncodingPlan"));
    }
}

#[test]
fn source_block_encoder_with_plan_error_parity_with_new() {
    for &k in &[10u32, 11] {
        let plan = EncodingPlan::new(k).unwrap();
        assert_eq!(
            SourceBlockEncoder::with_plan(&plan, 0, &[]).unwrap_err(),
            SourceBlockEncoder::new(k, 0, &[]).unwrap_err()
        );
        assert_eq!(
            SourceBlockEncoder::with_plan(&plan, 4, &[0u8; 3]).unwrap_err(),
            SourceBlockEncoder::new(k, 4, &[0u8; 3]).unwrap_err()
        );
        let too_long = vec![0u8; k as usize * 4 + 1];
        assert_eq!(
            SourceBlockEncoder::with_plan(&plan, 4, &too_long).unwrap_err(),
            SourceBlockEncoder::new(k, 4, &too_long).unwrap_err()
        );
        assert_eq!(
            SourceBlockEncoder::with_plan(&plan, usize::MAX, &[]).unwrap_err(),
            SourceBlockEncoder::new(k, usize::MAX, &[]).unwrap_err()
        );
    }

    let plan1 = EncodingPlan::new(1).unwrap();
    let mut enc = SourceBlockEncoder::with_plan(&plan1, 4, &[1, 2, 3, 4]).unwrap();
    assert!(matches!(
        enc.encode_into(esi(0), &mut [0u8; 3]),
        Err(raptor_q::EncodeError::WrongBufferSize {
            expected: 4,
            got: 3
        })
    ));
}

#[test]
fn encoding_plan_reuses_across_symbol_sizes_and_k_padding() {
    // Exercise both K < K' (7 -> 10, 100 -> 101) and K == K' (10 -> 10, 101 -> 101)
    // across unaligned and aligned symbol sizes using a single compiled plan per K.
    for &k in &[7u32, 10, 100, 101] {
        let plan = EncodingPlan::new(k).unwrap();
        for &t in &[1usize, 3, 17, 64] {
            let source = noise(k as usize * t, 0x91A4 ^ (u64::from(k) << 16) ^ t as u64);
            let mut planned = SourceBlockEncoder::with_plan(&plan, t, &source).unwrap();
            let mut direct = SourceBlockEncoder::new(k, t, &source).unwrap();
            assert_eq!(planned.source_symbols(), k);

            let mut planned_out = vec![0u8; t];
            let mut direct_out = vec![0u8; t];

            // Systematic symbols match source and direct encoder.
            for m in 0..k {
                planned.encode_into(esi(m), &mut planned_out).unwrap();
                direct.encode_into(esi(m), &mut direct_out).unwrap();
                assert_eq!(planned_out, direct_out, "sys k={k} t={t} m={m}");
                assert_eq!(
                    planned_out.as_slice(),
                    &source[m as usize * t..(m as usize + 1) * t]
                );
            }

            // Repair symbols (low and high ESIs) match direct encoder byte-for-byte
            // and decode the original block cleanly.
            let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
            for offset in 0..k + 6 {
                let repair_esi = k + offset;
                planned
                    .encode_into(esi(repair_esi), &mut planned_out)
                    .unwrap();
                direct
                    .encode_into(esi(repair_esi), &mut direct_out)
                    .unwrap();
                assert_eq!(
                    planned_out, direct_out,
                    "repair k={k} t={t} esi={repair_esi}"
                );
                if !decoder.is_complete() {
                    decoder.push(esi(repair_esi), &planned_out).unwrap();
                }
            }
            assert_eq!(decoder.source_block(), Some(source.as_slice()));

            let high_esi = k + 5_000;
            planned
                .encode_into(esi(high_esi), &mut planned_out)
                .unwrap();
            direct.encode_into(esi(high_esi), &mut direct_out).unwrap();
            assert_eq!(planned_out, direct_out, "high repair k={k} t={t}");

            // Systematic symbols remain bit-identical after `direct` has
            // transitioned to its prepared intermediate-only representation.
            for m in 0..k {
                direct.encode_into(esi(m), &mut direct_out).unwrap();
                assert_eq!(
                    direct_out.as_slice(),
                    &source[m as usize * t..(m as usize + 1) * t],
                    "post-repair sys k={k} t={t} m={m}"
                );
            }
        }
    }
}

#[test]
fn decoder_with_mostly_systematic_traffic_sizes_and_grows_repairs_cleanly() {
    let (k, t) = (100u32, 16usize);
    let source = noise(k as usize * t, 0xDEC0_DE01);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();

    // Feed 90 systematic symbols first (missing = 10, proportional initial cap = 14).
    for m in 0..90u32 {
        decoder
            .push(esi(m), &source[m as usize * t..][..t])
            .unwrap();
    }

    // Feed repairs until complete, verifying proportional repair capacity
    // handles missing symbol recovery seamlessly.
    let mut out = vec![0u8; t];
    let mut r = k;
    while !decoder.is_complete() {
        encoder.encode_into(esi(r), &mut out).unwrap();
        decoder.push(esi(r), &out).unwrap();
        r += 1;
    }
    assert_eq!(decoder.source_block(), Some(source.as_slice()));
}
