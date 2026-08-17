//! Generator differentials against frozen oracle vectors: `Rand`,
//! `Tuple`, `Enc` supports, and the degree thresholds' boundaries.

#![cfg(feature = "internals")]

mod fixtures;

use raptor_q::parameters::Parameters;
use raptor_q::rand::rand;
use raptor_q::tuple::{deg, enc_support, tuple};

#[test]
fn rand_matches_oracle() {
    for &(y, i, m, expected) in fixtures::RAND_CASES {
        assert_eq!(rand(y, i, m), expected, "Rand[{y},{i},{m}]");
    }
}

#[test]
fn tuples_match_oracle() {
    for &(k, x, d, a, b, d1, a1, b1) in fixtures::TUPLE_CASES {
        let params = Parameters::for_k(k).unwrap();
        let t = tuple(&params, x);
        assert_eq!(
            (t.d, t.a, t.b, t.d1, t.a1, t.b1),
            (d, a, b, d1, a1, b1),
            "K={k} X={x}"
        );
    }
}

#[test]
fn supports_match_oracle() {
    for &(k, x, expected) in fixtures::SUPPORT_CASES {
        let params = Parameters::for_k(k).unwrap();
        let t = tuple(&params, x);
        let mut scratch = [0u32; 33];
        let support = enc_support(&params, &t, &mut scratch);
        assert_eq!(support, expected, "K={k} X={x}");
    }
}

#[test]
fn degree_thresholds_cover_every_interval_boundary() {
    // Every threshold f[d] at -1/0/+1 with the minimum W.
    let w = 17u32;
    for &f in &raptor_q::DEGREE_THRESHOLDS {
        for v in [f.saturating_sub(1), f, f + 1] {
            let expected = raptor_q::DEGREE_THRESHOLDS
                .iter()
                .filter(|&&t| t <= v)
                .count() as u32;
            assert_eq!(deg(v, w), expected.min(w - 2), "v={v}");
        }
    }
    assert_eq!(deg(1_048_575, w), 15, "capped at W-2");
}
