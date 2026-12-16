//! Wire vectors for the OTI (independently laid out, not round-tripped),
//! rejection cases, and the partition geometry oracle.

use raptor_q::{
    EncodingSymbolId, Geometry, InternalSymbolId, MAX_TRANSFER_LENGTH, Oti, OtiError, Packet,
    PayloadId, SourceBlockNumber,
};

fn esi(v: u32) -> EncodingSymbolId {
    EncodingSymbolId::new(v).expect("24-bit ESI")
}

#[test]
fn oti_layout_matches_independent_vector() {
    // F = 100000 (0x000186A0), reserved 0, T = 1024, Z = 2, N = 3, Al = 4.
    let expect = [
        0x00, 0x00, 0x01, 0x86, 0xA0, 0x00, 0x04, 0x00, 0x02, 0x00, 0x03, 0x04,
    ];
    let oti = Oti::new(100_000, 1024, 2, 3, 4).expect("valid OTI");
    let mut bytes = [0u8; 12];
    oti.write_to(&mut bytes);
    assert_eq!(bytes, expect);
    let parsed = Oti::parse(&expect).expect("valid wire bytes");
    assert_eq!(parsed, oti);
}

#[test]
fn oti_max_transfer_length_bound() {
    // Erratum 5548: F <= 255 * 56403 * 65535.
    assert_eq!(MAX_TRANSFER_LENGTH, 942_574_504_275);
    let max = Oti::new(MAX_TRANSFER_LENGTH, 65_535, 255, 1, 1).expect("max F accepted");
    assert!(Oti::new(MAX_TRANSFER_LENGTH + 1, 65_535, 255, 1, 1).is_err());
    let mut overflow = [0u8; 12];
    max.write_to(&mut overflow);
    // F = max + 1 = 0xDB75_D1B1_54, still a 40-bit value.
    overflow[..5].copy_from_slice(&[0xDB, 0x75, 0xD1, 0xB1, 0x54]);
    assert!(Oti::parse(&overflow).is_err());
}

#[test]
fn oti_rejects_malformed_wire() {
    assert!(matches!(
        Oti::parse(&[0u8; 11]),
        Err(OtiError::Wire(raptor_q::WireError::Truncated { .. }))
    ));
    let mut reserved = [
        0x00, 0x00, 0x01, 0x86, 0xA0, 0x7F, 0x04, 0x00, 0x01, 0x00, 0x01, 0x04,
    ];
    assert!(matches!(
        Oti::parse(&reserved),
        Err(OtiError::Wire(raptor_q::WireError::ReservedNotZero { .. }))
    ));
    reserved[5] = 0;
    assert!(Oti::parse(&reserved).is_ok());
    // Zero and unaligned parameters.
    assert!(Oti::new(100, 0, 1, 1, 1).is_err());
    assert!(Oti::new(100, 8, 0, 1, 1).is_err());
    assert!(Oti::new(100, 8, 1, 0, 1).is_err());
    assert!(Oti::new(100, 8, 1, 1, 0).is_err());
    assert!(Oti::new(100, 8, 1, 1, 3).is_err());
    // A block exceeding 56403 symbols.
    assert!(matches!(
        Oti::new(56_404 * 4, 4, 1, 1, 1),
        Err(OtiError::Parameter(_))
    ));
}

fn split(i: u64, j: u64) -> (u64, u64, u64, u64) {
    let is = i / j;
    (i.div_ceil(j), is, i - is * j, j - (i - is * j))
}

/// An independent partition model: rebuild every symbol of every block
/// straight from the RFC's object layout (blocks contiguous; sub-blocks
/// contiguous within a block, each holding K sub-symbols; symbol m is the
/// concatenation of its N sub-symbols) and compare with `Geometry`.
#[test]
fn partition_agrees_with_labelled_offset_model() {
    let cases: &[(u64, u16, u8, u16, u8)] = &[
        (1000, 16, 1, 1, 1),
        (1001, 16, 1, 1, 1),
        (1, 1, 1, 1, 1),
        (505, 10, 7, 3, 1),
        (4096, 12, 2, 5, 2),
        (999, 24, 3, 4, 4),
        (12, 4, 3, 2, 2),
    ];
    for &(f, t, z, n, al) in cases {
        let oti = Oti::new(f, t, z, n, al).expect("valid case");
        let geo = Geometry::new(oti).expect("valid geometry");
        let kt = f.div_ceil(u64::from(t));
        let padded: Vec<u8> = {
            let mut v = (0..f as u32).map(|i| (i % 251) as u8).collect::<Vec<_>>();
            v.resize((kt * u64::from(t)) as usize, 0);
            v
        };
        let (kl, ks, zl, _zs) = split(kt, u64::from(z));
        let (tl, ts, nl, _ns) = split(u64::from(t) / u64::from(al), u64::from(n));

        let mut block_offset = 0u64;
        for sbn in 0..z {
            let k_here = if u64::from(sbn) < zl { kl } else { ks };
            assert_eq!(u64::from(geo.source_block_symbols(sbn)), k_here);
            assert_eq!(geo.source_block_offset(sbn), block_offset);

            let sizes: Vec<usize> = (0..n)
                .map(|j| {
                    let units = if u64::from(j) < nl { tl } else { ts };
                    (units * u64::from(al)) as usize
                })
                .collect();
            // Sub-block j starts (within the block) after all earlier
            // sub-blocks' K sub-symbols.
            let mut sub_block_start = 0usize;
            let mut starts = Vec::with_capacity(n as usize);
            for &s in &sizes {
                starts.push(sub_block_start);
                sub_block_start += s * k_here as usize;
            }

            // Model symbols and the slab: K contiguous T-byte symbols.
            let mut slab = vec![0xAAu8; k_here as usize * usize::from(t)];
            let mut symbol = vec![0u8; usize::from(t)];
            for m in 0..k_here as usize {
                let mut model = Vec::with_capacity(usize::from(t));
                for j in 0..n as usize {
                    let src = block_offset as usize + starts[j] + m * sizes[j];
                    model.extend_from_slice(&padded[src..src + sizes[j]]);
                }
                geo.scatter_symbol(&mut slab, m as u32, &model);
                geo.gather_symbol(&slab, m as u32, &mut symbol);
                assert_eq!(symbol, model, "f={f} t={t} sbn={sbn} m={m}");
            }
            block_offset += k_here * u64::from(t);
        }
        assert_eq!(geo.padding(), kt * u64::from(t) - f, "padding is Kt*T - F");
    }
}

#[test]
fn identifier_accessors_report_wrapped_values() {
    let id = PayloadId::new(SourceBlockNumber::new(0xAB), esi(0x123_456));
    assert_eq!(id.source_block(), SourceBlockNumber::new(0xAB));
    assert_eq!(id.source_block().get(), 0xAB);
    assert_eq!(id.encoding_symbol_id(), esi(0x123_456));
    assert_eq!(id.encoding_symbol_id().get(), 0x123_456);

    let body = [0u8; 8];
    let packet = Packet::new(id, 4, &body).expect("two whole symbols");
    assert_eq!(packet.payload_id(), id);
}

#[test]
fn encoding_symbol_id_domain_ends_at_24_bits() {
    assert_eq!(
        EncodingSymbolId::new((1 << 24) - 1).map(EncodingSymbolId::get),
        Some((1 << 24) - 1)
    );
    assert_eq!(EncodingSymbolId::new(1 << 24), None);
}

#[test]
fn internal_symbol_id_wraps_any_raw_value() {
    assert_eq!(InternalSymbolId::new(0xFFFF_FFFF).get(), 0xFFFF_FFFF);
}
