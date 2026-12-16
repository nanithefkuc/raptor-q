//! Object-delivery round-trips over varied geometries — multiple source
//! blocks, sub-blocked (`N > 1`) strided symbols, uneven partitions,
//! short final symbols — plus the payload-ID wire vectors.

use raptor_q::{
    DecodeStatus, EncodeError, EncodingSymbolId, Geometry, ObjectDecodeError, ObjectDecoder,
    ObjectEncodeError, ObjectEncoder, Oti, Packet, ParameterError, PayloadId, SourceBlockNumber,
    WireError,
};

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

fn esi(v: u32) -> EncodingSymbolId {
    EncodingSymbolId::new(v).expect("24-bit ESI")
}

#[test]
fn object_roundtrips_over_varied_geometries() {
    let cases: &[(u64, u16, u8, u16, u8)] = &[
        (1000, 16, 1, 1, 1),
        (1001, 16, 1, 1, 1),
        (1, 1, 1, 1, 1),
        (7, 3, 1, 1, 1),
        (505, 10, 7, 3, 1),
        (4096, 12, 2, 5, 2),
        (999, 24, 3, 4, 4),
        (12, 4, 3, 2, 2),
        (200_000, 64, 3, 2, 8),
    ];
    for &(f, t, z, n, al) in cases {
        let object = noise(f as usize, 0x0BF5 ^ f);
        let oti = Oti::new(f, t, z, n, al).expect("valid OTI");
        let geometry = Geometry::new(oti).expect("valid geometry");
        let geometry2 = Geometry::new(oti).expect("valid geometry");
        let mut encoder = ObjectEncoder::new(geometry, &object).expect("encoder");
        let mut decoder = ObjectDecoder::new(geometry2).expect("decoder");

        for sbn in 0..z {
            let k = encoder.source_block_symbols(sbn);
            let dropped = 1 + (u64::from(sbn) % 3).min(u64::from(k - 1));
            let mut out = vec![0u8; usize::from(t)];
            for esi_value in 0..k {
                if u64::from(k - esi_value) <= dropped {
                    continue; // lose the tail of each block's source symbols
                }
                encoder
                    .encode_into(SourceBlockNumber::new(sbn), esi(esi_value), &mut out)
                    .unwrap();
                decoder
                    .push(SourceBlockNumber::new(sbn), esi(esi_value), &out)
                    .unwrap();
            }
            // Repairs until this block completes.
            let mut repair = 0u32;
            while decoder.block_status(sbn).unwrap() != DecodeStatus::Complete {
                let repair_esi = k + repair;
                repair += 1;
                assert!(repair < 4 * k, "K={k} repair spiral");
                encoder
                    .encode_into(SourceBlockNumber::new(sbn), esi(repair_esi), &mut out)
                    .unwrap();
                decoder
                    .push(SourceBlockNumber::new(sbn), esi(repair_esi), &out)
                    .unwrap();
            }
        }
        assert!(decoder.is_complete());
        let mut recovered = vec![0u8; f as usize];
        decoder.write_object_into(&mut recovered).expect("complete");
        assert_eq!(&recovered, &object, "f={f} t={t} z={z} n={n} al={al}");
    }
}

#[test]
fn empty_object_short_circuits() {
    for z in [1u8, 3u8] {
        let oti = Oti::new(0, 16, z, 1, 1).expect("F=0 is representable");
        let geometry = Geometry::new(oti).expect("valid");
        let geometry2 = Geometry::new(oti).expect("valid");
        assert_eq!(
            geometry.unpadded_symbol_len(SourceBlockNumber::new(0), esi(0)),
            None
        );
        let mut encoder = ObjectEncoder::new(geometry, &[]).expect("empty encodes trivially");
        assert_eq!(encoder.source_block_symbols(0), 0);
        assert_eq!(
            encoder.encode_into(SourceBlockNumber::new(0), esi(0), &mut [0u8; 16]),
            Err(ObjectEncodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                }
            ))
        );
        let mut decoder = ObjectDecoder::new(geometry2).expect("empty decodes trivially");
        assert!(decoder.is_complete());
        for sbn in 0..z {
            assert_eq!(decoder.block_status(sbn), Ok(DecodeStatus::Complete));
        }
        assert_eq!(
            decoder.block_status(z),
            Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "source block number out of range",
                }
            ))
        );
        assert_eq!(
            decoder.push(SourceBlockNumber::new(0), esi(0), &[0u8; 16]),
            Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                }
            ))
        );
        let pkt = Packet::new(
            PayloadId::new(SourceBlockNumber::new(0), esi(0)),
            16,
            &[0u8; 16],
        )
        .expect("valid packet");
        assert_eq!(
            decoder.push_packet(pkt),
            Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry {
                    reason: "empty object has no symbols",
                }
            ))
        );
        decoder.write_object_into(&mut []).expect("zero octets out");
    }
}

#[test]
fn payload_id_layout_matches_independent_vector() {
    let id = PayloadId::new(SourceBlockNumber::new(0xAB), esi(0x123_456));
    let mut bytes = [0u8; 4];
    id.write_to(&mut bytes);
    assert_eq!(bytes, [0xAB, 0x12, 0x34, 0x56]);
    assert_eq!(PayloadId::parse(&bytes).unwrap(), id);
    assert!(matches!(
        PayloadId::parse(&[0xAB, 0x12]),
        Err(WireError::Truncated { .. })
    ));
}

#[test]
fn packets_iterate_consecutive_symbols_with_short_tail() {
    let id = PayloadId::new(SourceBlockNumber::new(3), esi(7));
    let body = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10]; // 2 whole 4-octet symbols + 2-octet short tail
    let packet = Packet::new(id, 4, &body).expect("body spans at least one symbol");
    assert_eq!(packet.symbol_size(), 4);
    assert_eq!(packet.whole_symbols(), 2);
    assert_eq!(packet.symbol_count(), 3);
    assert!(packet.has_short_tail());
    assert_eq!(packet.symbol(0), Some((esi(7), &body[0..4])));
    assert_eq!(packet.symbol(1), Some((esi(8), &body[4..8])));
    assert_eq!(packet.symbol(2), Some((esi(9), &body[8..10])));
    assert!(packet.symbol(3).is_none());

    let mut iter = packet.symbols();
    assert_eq!(iter.len(), 3);
    assert_eq!(iter.next(), Some((esi(7), &body[0..4])));
    assert_eq!(iter.len(), 2);
    let collected: Vec<_> = iter.collect();
    assert_eq!(
        collected,
        vec![(esi(8), &body[4..8]), (esi(9), &body[8..10])]
    );

    // G = 1 short tail (1..T octets) is legal per RFC 6330 §4.4.2.
    let short_single = Packet::new(id, 4, &[0xAA, 0xBB, 0xCC]).expect("G=1 short tail");
    assert_eq!(short_single.whole_symbols(), 0);
    assert_eq!(short_single.symbol_count(), 1);
    assert!(short_single.has_short_tail());
    assert_eq!(
        short_single.symbol(0),
        Some((esi(7), &[0xAAu8, 0xBB, 0xCC][..]))
    );

    // Empty body, invalid symbol sizes, and 24-bit ESI overflow are rejected upfront.
    assert_eq!(
        Packet::new(id, 4, &[]),
        Err(WireError::Truncated { needed: 1, got: 0 })
    );
    assert_eq!(
        Packet::new(id, 0, &[0u8; 4]),
        Err(WireError::FieldOutOfRange {
            field: "symbol size T",
            value: 0,
            max: u64::from(u16::MAX),
        })
    );
    assert_eq!(
        Packet::new(id, usize::from(u16::MAX) + 1, &[0u8; 4]),
        Err(WireError::FieldOutOfRange {
            field: "symbol size T",
            value: u64::from(u16::MAX) + 1,
            max: u64::from(u16::MAX),
        })
    );
    let max_id = PayloadId::new(SourceBlockNumber::new(0), esi(EncodingSymbolId::MAX_VALUE));
    assert!(Packet::new(max_id, 4, &[0u8; 4]).is_ok());
    assert_eq!(
        Packet::new(max_id, 4, &[0u8; 5]),
        Err(WireError::FieldOutOfRange {
            field: "encoding symbol ID",
            value: u64::from(EncodingSymbolId::MAX_VALUE) + 1,
            max: u64::from(EncodingSymbolId::MAX_VALUE),
        })
    );
}

fn geometry_for(f: u64, t: u16, z: u8, n: u16, al: u8) -> Geometry {
    Geometry::new(Oti::new(f, t, z, n, al).expect("valid OTI")).expect("valid geometry")
}

#[test]
fn geometry_reports_total_symbols_and_oti() {
    let geometry = geometry_for(1001, 16, 2, 1, 1);
    assert_eq!(geometry.total_symbols(), 63, "ceil(1001/16)");
    assert_eq!(geometry.oti().transfer_length(), 1001);
    // A partition with an exact fit and one with a coding-padding tail.
    assert_eq!(geometry_for(1000, 16, 2, 1, 1).total_symbols(), 63);
    assert_eq!(geometry_for(992, 16, 2, 1, 1).total_symbols(), 62);
}

#[test]
fn object_encoder_rejects_wrong_object_length() {
    let geometry = geometry_for(16, 4, 1, 1, 1);
    assert!(matches!(
        ObjectEncoder::new(geometry, &[0u8; 15]),
        Err(ObjectEncodeError::Parameter(
            ParameterError::InvalidGeometry {
                reason: "object must be exactly F octets",
            }
        ))
    ));
    let geometry = geometry_for(16, 4, 1, 1, 1);
    assert!(matches!(
        ObjectEncoder::new(geometry, &[0u8; 17]),
        Err(ObjectEncodeError::Parameter(
            ParameterError::InvalidGeometry {
                reason: "object must be exactly F octets",
            }
        ))
    ));
}

#[test]
fn object_encoder_exposes_geometry_and_rejects_unknown_blocks() {
    let object = vec![0x5Au8; 96];
    let mut encoder = ObjectEncoder::new(geometry_for(96, 16, 3, 1, 1), &object).expect("encoder");
    assert_eq!(encoder.geometry().oti().source_blocks(), 3);

    let mut out = vec![0u8; 16];
    assert_eq!(
        encoder.encode_into(SourceBlockNumber::new(3), esi(0), &mut out),
        Err(ObjectEncodeError::Parameter(
            ParameterError::InvalidGeometry {
                reason: "source block number out of range",
            }
        ))
    );
    let mut short = vec![0u8; 15];
    assert_eq!(
        encoder.encode_into(SourceBlockNumber::new(0), esi(0), &mut short),
        Err(ObjectEncodeError::Encode(EncodeError::WrongBufferSize {
            expected: 16,
            got: 15,
        }))
    );
}

#[test]
fn object_decoder_exposes_geometry_and_rejects_unknown_blocks() {
    let mut decoder = ObjectDecoder::new(geometry_for(96, 16, 3, 1, 1)).expect("decoder");
    assert_eq!(decoder.geometry().oti().source_blocks(), 3);

    let expected = ObjectDecodeError::Parameter(ParameterError::InvalidGeometry {
        reason: "source block number out of range",
    });
    assert_eq!(decoder.block_status(3), Err(expected));
    assert_eq!(
        decoder.push(SourceBlockNumber::new(3), esi(0), &[0u8; 16]),
        Err(expected)
    );
}

#[test]
fn object_write_rejects_an_unrecovered_block() {
    for (f, t, z, n, al) in [(96u64, 16u16, 3u8, 1u16, 1u8), (96, 16, 3, 4, 4)] {
        let mut decoder = ObjectDecoder::new(geometry_for(f, t, z, n, al)).expect("decoder");
        // Wrong length still wins: the output check precedes recovery.
        let mut wrong = vec![0u8; 95];
        assert!(matches!(
            decoder.write_object_into(&mut wrong),
            Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry { .. }
            ))
        ));
        // Complete only the first block: the second is still open.
        let mut out = vec![0u8; usize::from(t)];
        for esi_value in 0..2u32 {
            let mut encoder =
                ObjectEncoder::new(geometry_for(f, t, z, n, al), &[0x33u8; 96]).expect("encoder");
            encoder
                .encode_into(SourceBlockNumber::new(0), esi(esi_value), &mut out)
                .unwrap();
            decoder
                .push(SourceBlockNumber::new(0), esi(esi_value), &out)
                .unwrap();
        }
        let mut recovered = vec![0u8; 96];
        assert_eq!(
            decoder.write_object_into(&mut recovered),
            Err(ObjectDecodeError::Incomplete {
                sbn: SourceBlockNumber::new(1),
            })
        );
    }
}

/// Regression for C1: when `N > 1` and `Kt * T > F`, coding padding in the
/// final block's systematic symbols must be strictly zero (never stale bytes
/// from earlier symbols), and losing earlier symbols must still recover cleanly.
#[test]
fn sub_blocked_padded_objects_zero_padding_and_recover_lost_head() {
    let cases: &[(u64, u16, u8, u16, u8)] = &[
        (13, 8, 1, 2, 4),   // Kt*T - F = 3 < TS*Al = 4 (only m=1 padded)
        (9, 8, 1, 2, 4),    // Kt*T - F = 7 > TS*Al = 4 (both m=0 and m=1 padded)
        (505, 10, 7, 3, 1), // uneven ZL/ZS and NL/NS + padding
        (25, 8, 2, 2, 4),   // Z=2, padded second block
    ];
    for &(f, t, z, n, al) in cases {
        let object: Vec<u8> = (0..f as usize).map(|i| 0x41 + (i % 190) as u8).collect();
        let geo = geometry_for(f, t, z, n, al);
        let geo2 = geo.clone();
        let mut encoder = ObjectEncoder::new(geo.clone(), &object).expect("encoder");
        let mut decoder = ObjectDecoder::new(geo2).expect("decoder");

        // Verify exact zero padding bytes in every source symbol of the final block.
        let last_sbn = SourceBlockNumber::new(z - 1);
        let k_last = geo.source_block_symbols(z - 1);
        let mut sym = vec![0u8; usize::from(t)];
        for m in 0..k_last {
            encoder.encode_into(last_sbn, esi(m), &mut sym).unwrap();
            let unpadded = geo.unpadded_symbol_len(last_sbn, esi(m)).unwrap();
            assert!(
                sym[unpadded..].iter().all(|&b| b == 0),
                "non-zero coding padding for f={f} t={t} z={z} n={n} al={al} m={m}: {sym:?}"
            );
        }

        // Recover every block while specifically dropping m = 0 (head loss)
        // and relying on padded tail source symbols + repairs.
        for sbn in 0..z {
            let k = encoder.source_block_symbols(sbn);
            for m in 1..k {
                encoder
                    .encode_into(SourceBlockNumber::new(sbn), esi(m), &mut sym)
                    .unwrap();
                decoder
                    .push(SourceBlockNumber::new(sbn), esi(m), &sym)
                    .unwrap();
            }
            let mut repair = 0u32;
            while decoder.block_status(sbn).unwrap() != DecodeStatus::Complete {
                encoder
                    .encode_into(SourceBlockNumber::new(sbn), esi(k + repair), &mut sym)
                    .unwrap();
                decoder
                    .push(SourceBlockNumber::new(sbn), esi(k + repair), &sym)
                    .unwrap();
                repair += 1;
                assert!(repair < 4 * k);
            }
        }
        let mut recovered = vec![0u8; f as usize];
        decoder.write_object_into(&mut recovered).unwrap();
        assert_eq!(recovered, object, "f={f} t={t} z={z} n={n} al={al}");
    }
}

#[test]
fn push_packet_handles_short_tails_and_enforces_framing_atomically() {
    // 1. G = 1 short tail (F = 5, T = 16, N = 1).
    {
        let object = noise(5, 0x1001);
        let geo = geometry_for(5, 16, 1, 1, 1);
        let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
        let mut full = vec![0u8; 16];
        enc.encode_into(SourceBlockNumber::new(0), esi(0), &mut full)
            .unwrap();
        let unpadded = geo
            .unpadded_symbol_len(SourceBlockNumber::new(0), esi(0))
            .unwrap();
        assert_eq!(unpadded, 5);
        let pkt = Packet::new(
            PayloadId::new(SourceBlockNumber::new(0), esi(0)),
            16,
            &full[..unpadded],
        )
        .unwrap();
        assert_eq!(dec.push_packet(pkt).unwrap(), DecodeStatus::Complete);
        let mut out = vec![0u8; 5];
        dec.write_object_into(&mut out).unwrap();
        assert_eq!(out, object);
    }

    // 2. G = 3 multi-symbol source packet ending in a short tail (F = 37, T = 16).
    {
        let object = noise(37, 0x1002);
        let geo = geometry_for(37, 16, 1, 1, 1);
        let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
        let mut body = Vec::new();
        let mut full = vec![0u8; 16];
        for m in 0..3u32 {
            enc.encode_into(SourceBlockNumber::new(0), esi(m), &mut full)
                .unwrap();
            let len = geo
                .unpadded_symbol_len(SourceBlockNumber::new(0), esi(m))
                .unwrap();
            body.extend_from_slice(&full[..len]);
        }
        assert_eq!(body.len(), 37);
        let pkt =
            Packet::new(PayloadId::new(SourceBlockNumber::new(0), esi(0)), 16, &body).unwrap();
        assert_eq!(dec.push_packet(pkt).unwrap(), DecodeStatus::Complete);
        let mut out = vec![0u8; 37];
        dec.write_object_into(&mut out).unwrap();
        assert_eq!(out, object);
    }

    // 3. N > 1 short tails: (13, 8, 1, 2, 4) and (9, 8, 1, 2, 4).
    for &(f, t, z, n, al, expected_lens) in &[
        (13u64, 8u16, 1u8, 2u16, 4u8, [8usize, 5usize]),
        (9u64, 8u16, 1u8, 2u16, 4u8, [5usize, 4usize]),
    ] {
        let object = noise(f as usize, 0x1003 ^ f);
        let geo = geometry_for(f, t, z, n, al);
        let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
        let mut full = vec![0u8; usize::from(t)];
        for (m, &expected_len) in expected_lens.iter().enumerate() {
            let sbn = SourceBlockNumber::new(0);
            assert_eq!(
                geo.unpadded_symbol_len(sbn, esi(m as u32)),
                Some(expected_len)
            );
            enc.encode_into(sbn, esi(m as u32), &mut full).unwrap();
            let pkt = Packet::new(
                PayloadId::new(sbn, esi(m as u32)),
                usize::from(t),
                &full[..expected_len],
            )
            .unwrap();
            dec.push_packet(pkt).unwrap();
        }
        assert!(dec.is_complete());
        let mut out = vec![0u8; f as usize];
        dec.write_object_into(&mut out).unwrap();
        assert_eq!(out, object);
    }

    // 4. Atomic framing rejections (no partial mutation on failure).
    {
        let geo = geometry_for(37, 16, 1, 1, 1); // K = 3, last unpadded = 5
        let mut dec = ObjectDecoder::new(geo).unwrap();
        let sbn0 = SourceBlockNumber::new(0);

        // Wrong symbol size in Packet.
        let wrong_t = Packet::new(PayloadId::new(sbn0, esi(0)), 8, &[0u8; 8]).unwrap();
        assert!(matches!(
            dec.push_packet(wrong_t),
            Err(ObjectDecodeError::Wire(WireError::MalformedPacket { .. }))
        ));

        // Out-of-range SBN.
        let bad_sbn = Packet::new(
            PayloadId::new(SourceBlockNumber::new(1), esi(0)),
            16,
            &[0u8; 16],
        )
        .unwrap();
        assert!(matches!(
            dec.push_packet(bad_sbn),
            Err(ObjectDecodeError::Parameter(
                ParameterError::InvalidGeometry { .. }
            ))
        ));

        // Mixed source + repair (ESI 2 is last source, ESI 3 is repair).
        let mixed = Packet::new(PayloadId::new(sbn0, esi(2)), 16, &[0u8; 32]).unwrap();
        assert!(matches!(
            dec.push_packet(mixed),
            Err(ObjectDecodeError::Wire(WireError::MalformedPacket { .. }))
        ));

        // Short repair packet (repairs MUST be full T octets).
        let short_repair = Packet::new(PayloadId::new(sbn0, esi(3)), 16, &[0u8; 5]).unwrap();
        assert_eq!(
            dec.push_packet(short_repair),
            Err(ObjectDecodeError::Wire(WireError::Truncated {
                needed: 16,
                got: 5,
            }))
        );

        // Non-padded source symbol sent short.
        let short_non_tail = Packet::new(PayloadId::new(sbn0, esi(0)), 16, &[0u8; 5]).unwrap();
        assert_eq!(
            dec.push_packet(short_non_tail),
            Err(ObjectDecodeError::Wire(WireError::Truncated {
                needed: 16,
                got: 5,
            }))
        );

        // Padded final source symbol with wrong truncated length:
        // shorter than unpadded (got=3 < unpadded=5) reports needed=5;
        // partial padding (unpadded=5 < got=7 < T=16) reports needed=16.
        let too_short_tail = Packet::new(PayloadId::new(sbn0, esi(1)), 16, &[0u8; 19]).unwrap();
        assert_eq!(
            dec.push_packet(too_short_tail),
            Err(ObjectDecodeError::Wire(WireError::Truncated {
                needed: 5,
                got: 3,
            }))
        );
        let bad_tail = Packet::new(PayloadId::new(sbn0, esi(1)), 16, &[0u8; 23]).unwrap();
        assert_eq!(
            dec.push_packet(bad_tail),
            Err(ObjectDecodeError::Wire(WireError::Truncated {
                needed: 16,
                got: 7,
            }))
        );

        // None of the rejected multi-symbol packets mutated block 0!
        assert_eq!(
            dec.block_status(0),
            Ok(DecodeStatus::NeedMoreSymbols {
                received: 0,
                rank: None,
            })
        );
    }
}

#[test]
fn geometry_sub_block_offset_and_unpadded_len_match_layout() {
    let geo = geometry_for(505, 10, 7, 3, 1);
    assert_eq!(geo.sub_symbol_sizes(), &[4, 3, 3]);
    // Block 0 has K = ceil(51/7) = 8 symbols -> sub-blocks at 0, 32, 56.
    assert_eq!(geo.source_block_symbols(0), 8);
    assert_eq!(geo.sub_block_offset(0, 0), 0);
    assert_eq!(geo.sub_block_offset(0, 1), 32);
    assert_eq!(geo.sub_block_offset(0, 2), 56);
    // Block 1 starts at 80, K = 8 -> sub-blocks at 80, 112, 136.
    assert_eq!(geo.sub_block_offset(1, 0), 80);
    assert_eq!(geo.sub_block_offset(1, 1), 112);
    assert_eq!(geo.sub_block_offset(1, 2), 136);
    // Out-of-range SBN returns None for unpadded_symbol_len; non-final block or repair returns Some(T).
    assert_eq!(
        geo.unpadded_symbol_len(SourceBlockNumber::new(7), esi(0)),
        None
    );
    assert_eq!(
        geo.unpadded_symbol_len(SourceBlockNumber::new(0), esi(0)),
        Some(10)
    );
    assert_eq!(
        geo.unpadded_symbol_len(SourceBlockNumber::new(6), esi(100)),
        Some(10)
    );
}

#[test]
#[should_panic(expected = "sbn 3 out of range")]
fn geometry_source_block_symbols_panics_out_of_range() {
    let geo = geometry_for(96, 16, 3, 1, 1);
    let _ = geo.source_block_symbols(3);
}

#[test]
#[should_panic(expected = "sbn 3 out of range")]
fn geometry_source_block_offset_panics_out_of_range() {
    let geo = geometry_for(96, 16, 3, 1, 1);
    let _ = geo.source_block_offset(3);
}

#[test]
#[should_panic(expected = "sub_block 2 out of range")]
fn geometry_sub_block_offset_panics_out_of_range() {
    let geo = geometry_for(96, 16, 3, 2, 1);
    let _ = geo.sub_block_offset(0, 2);
}

#[test]
#[should_panic(expected = "k must be positive")]
fn esi_to_internal_panics_when_k_is_zero() {
    let _ = esi(0).to_internal(0, 10);
}

#[test]
#[should_panic(expected = "must not exceed k_prime")]
fn esi_to_internal_panics_when_k_exceeds_k_prime() {
    let _ = esi(0).to_internal(11, 10);
}

#[test]
#[should_panic(expected = "k_prime exceeds 56403")]
fn esi_to_internal_panics_when_k_prime_exceeds_max() {
    let _ = esi(0).to_internal(10, 56_404);
}

#[test]
fn object_write_rejects_wrong_output_length() {
    let geometry = geometry_for(96, 16, 3, 1, 1);
    let mut encoder =
        ObjectEncoder::new(geometry_for(96, 16, 3, 1, 1), &[0x77u8; 96]).expect("encoder");
    let mut decoder = ObjectDecoder::new(geometry).expect("decoder");
    let mut out = vec![0u8; 16];
    for sbn in 0..3u8 {
        for esi_value in 0..2u32 {
            encoder
                .encode_into(SourceBlockNumber::new(sbn), esi(esi_value), &mut out)
                .unwrap();
            decoder
                .push(SourceBlockNumber::new(sbn), esi(esi_value), &out)
                .unwrap();
        }
    }
    assert!(decoder.is_complete());
    let mut wrong = vec![0u8; 95];
    assert_eq!(
        decoder.write_object_into(&mut wrong),
        Err(ObjectDecodeError::Parameter(
            ParameterError::InvalidGeometry {
                reason: "output must be exactly F octets",
            }
        ))
    );
}
