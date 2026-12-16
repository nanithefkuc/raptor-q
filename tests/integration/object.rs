//! Object-delivery round-trips over varied geometries — multiple source
//! blocks, sub-blocked (`N > 1`) strided symbols, uneven partitions,
//! short final symbols — plus the payload-ID wire vectors.

use raptor_q::{
    DecodeError, DecodeStatus, EncodeError, EncodingSymbolId, Geometry, ObjectDecodeError,
    ObjectDecoder, ObjectEncodeError, ObjectEncoder, Oti, Packet, ParameterError, PayloadId,
    SourceBlockNumber, WireError,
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
        (4096, 8, 2, 5, 2),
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
    let oti = Oti::new(0, 16, 1, 1, 1).expect("F=0 is representable");
    let geometry = Geometry::new(oti).expect("valid");
    let geometry2 = Geometry::new(oti).expect("valid");
    let encoder = ObjectEncoder::new(geometry, &[]).expect("empty encodes trivially");
    assert_eq!(encoder.source_block_symbols(0), 0);
    let decoder = ObjectDecoder::new(geometry2).expect("empty decodes trivially");
    assert!(decoder.is_complete());
    decoder.write_object_into(&mut []).expect("zero octets out");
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
    let body = [0u8; 10]; // 2 whole 4-octet symbols + 2-octet short tail
    let packet = Packet::new(id, 4, &body).expect("body spans at least one symbol");
    assert_eq!(packet.whole_symbols(), 2);
    assert!(packet.has_short_tail());
    assert_eq!(packet.symbol(0).unwrap().0, esi(7));
    assert_eq!(packet.symbol(1).unwrap().0, esi(8));
    assert_eq!(packet.symbol(2).unwrap().1.len(), 2, "short tail exposed");
    assert!(packet.symbol(3).is_none());
    assert!(matches!(
        Packet::new(id, 4, &[0u8; 3]),
        Err(WireError::Truncated { .. })
    ));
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
        Err(EncodeError::InvalidEncodingSymbolId { value: 3, max: 2 })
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
            Err(ObjectDecodeError::Decode(DecodeError::WrongSymbolSize {
                expected: usize::from(t),
                got: 0,
            }))
        );
    }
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
