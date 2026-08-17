//! Constraint-row fingerprints against the frozen oracle hashes, and the
//! structural invariants of the streamed rows.

#![cfg(feature = "internals")]

mod fixtures;

use fgf::field::Elem;
use raptor_q::constraints::hdpc;
use raptor_q::constraints::ldpc;
use raptor_q::parameters::Parameters;

fn fnv64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn chain(rows: impl IntoIterator<Item = u64>) -> u64 {
    let mut acc: u64 = 0xcbf2_9ce4_8422_2325;
    for row_hash in rows {
        for b in row_hash.to_le_bytes() {
            acc ^= u64::from(b);
            acc = acc.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    acc
}

#[test]
fn ldpc_rows_match_oracle_fingerprints() {
    for &(k, expected, _) in fixtures::CONSTRAINT_FINGERPRINTS {
        let params = Parameters::for_k(k).unwrap();
        let hash = chain(ldpc::row_supports(&params).into_iter().map(|row| {
            let mut bytes = Vec::with_capacity(row.len() * 4);
            for c in row {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
            fnv64(&bytes)
        }));
        assert_eq!(hash, expected, "LDPC rows at K={k}");
    }
}

#[test]
fn hdpc_rows_match_oracle_fingerprints() {
    for &(k, _, expected) in fixtures::CONSTRAINT_FINGERPRINTS {
        let params = Parameters::for_k(k).unwrap();
        let hash = chain(hdpc::rows(&params).into_iter().map(|row| {
            let mut bytes = Vec::with_capacity(row.len() * 13);
            for &(column, coefficient) in &row {
                bytes.extend_from_slice(&column.to_le_bytes());
                bytes.extend_from_slice(&0u64.to_le_bytes());
                bytes.push(coefficient.0);
            }
            fnv64(&bytes)
        }));
        assert_eq!(hash, expected, "HDPC rows at K={k}");
    }
}

#[test]
fn ldpc_supports_are_sorted_and_distinct() {
    for k in [10u32, 100, 554, 1000, 56_403] {
        let params = Parameters::for_k(k).unwrap();
        for row in ldpc::row_supports(&params) {
            assert!(!row.is_empty());
            assert!(row.windows(2).all(|w| w[0] < w[1]), "K={k}");
        }
    }
}

#[test]
fn hdpc_supports_are_sorted_and_distinct() {
    for k in [10u32, 100, 554, 1000, 56_403] {
        let params = Parameters::for_k(k).unwrap();
        let rows = hdpc::rows(&params);
        assert_eq!(rows.len(), params.h as usize);
        for row in &rows {
            assert!(row.windows(2).all(|w| w[0].0 < w[1].0), "K={k}");
            assert!(row.iter().all(|&(_, c)| !c.is_zero()));
        }
    }
}
