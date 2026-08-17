//! Frozen-table provenance: the fingerprint, the structural identities
//! that make Table 2 self-describing, and the RFC spot values.

#![cfg(feature = "internals")]

use raptor_q::parameters::{Parameters, is_prime, smallest_prime_at_least};
use raptor_q::{DEGREE_THRESHOLDS, TABLE_2, V0, V1, V2, V3};

fn fnv64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[test]
fn frozen_tables_fingerprint() {
    // b7ef576f08f8ffcf — every V entry, every Table 2 row, every threshold,
    // little-endian u32, in declaration order.
    let mut flat = Vec::with_capacity(4 * (4 * 256 + 5 * 477 + 31));
    for table in [&V0, &V1, &V2, &V3] {
        for &v in table {
            flat.extend_from_slice(&v.to_le_bytes());
        }
    }
    for row in TABLE_2 {
        for &v in &row {
            flat.extend_from_slice(&v.to_le_bytes());
        }
    }
    for &v in &DEGREE_THRESHOLDS {
        flat.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(fnv64(&flat), 0xb7ef_576f_08f8_ffcf, "frozen tables changed");
}

#[test]
fn table_2_structure_is_valid() {
    assert_eq!(TABLE_2.len(), 477);
    assert_eq!(TABLE_2.first().unwrap(), &[10, 254, 7, 10, 17]);
    assert_eq!(TABLE_2.last().unwrap()[0], 56_403);
    for pair in TABLE_2.windows(2) {
        assert!(pair[0][0] < pair[1][0], "K' must ascend");
    }
    for &[k_prime, j, s, h, w] in &TABLE_2 {
        assert!(is_prime(s), "S({k_prime})={s} must be prime");
        assert!(is_prime(w), "W({k_prime})={w} must be prime");
        assert!(w > k_prime, "W must exceed K'");
        assert!((10..=16).contains(&h), "H out of range at {k_prime}");
        // The tuple-generator constants must stay inside u32 for every row.
        assert!(u64::from(j) * 997 + 53_591 + 1 < u64::from(u32::MAX));
        assert!(u64::from(10_267u32) * u64::from(j + 1) < u64::from(u32::MAX));
        assert!(
            u64::from(w) + u64::from(s) + u64::from(k_prime) + u64::from(h) < u64::from(u32::MAX)
        );
    }
}

#[test]
fn derived_identities_hold_for_every_row() {
    for row in TABLE_2 {
        let params = Parameters::for_k(row[0]).unwrap();
        assert_eq!(params.k_prime, row[0]);
        assert_eq!(params.l, params.k_prime + params.s + params.h);
        assert_eq!(params.p, params.l - params.w);
        assert_eq!(params.u, params.p - params.h);
        assert_eq!(params.b, params.w - params.s);
        assert_eq!(params.p1, smallest_prime_at_least(params.p));
    }
}

#[test]
fn k_lookup_pads_to_supported_rows() {
    // Every K in 1..=10 maps to the first row; K just past a row maps up.
    assert_eq!(Parameters::for_k(1).unwrap().k_prime, 10);
    assert_eq!(Parameters::for_k(10).unwrap().k_prime, 10);
    assert_eq!(Parameters::for_k(11).unwrap().k_prime, 12);
    assert_eq!(Parameters::for_k(56_403).unwrap().k_prime, 56_403);
    assert!(Parameters::for_k(56_404).is_err());
    assert!(Parameters::for_k(0).is_err());
}

#[test]
fn rfc_spot_values() {
    // Straight from the RFC text: V0[0..3], V1[0], V3[255].
    assert_eq!(&V0[..3], &[251_291_136, 3_952_231_631, 3_370_958_628]);
    assert_eq!(V1[0], 807_385_413);
    assert_eq!(V3[255], 3_432_275_192);
    assert_eq!(DEGREE_THRESHOLDS[1], 5243);
    assert_eq!(DEGREE_THRESHOLDS[30], 1_048_576);
}
