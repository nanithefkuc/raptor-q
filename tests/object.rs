//! Object-delivery round-trips over varied geometries — multiple source
//! blocks, sub-blocked (`N > 1`) strided symbols, uneven partitions,
//! short final symbols — plus the payload-ID wire vectors.

use raptor_q::{
    DecodeStatus, EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti, Packet, PayloadId,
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
