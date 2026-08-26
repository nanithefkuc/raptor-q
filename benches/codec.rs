//! Encoder preparation, repair throughput, and decode-by-loss benchmarks
//! by `K`. Records land in `BENCHMARKS.md`.

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use raptor_q::{
    EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti, SourceBlockDecoder,
    SourceBlockEncoder, SourceBlockNumber,
};
use std::hint::black_box;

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

fn prepare(c: &mut Criterion) {
    let mut group = c.benchmark_group("prepare");
    for &k in &[10u32, 100, 1000, 56_403] {
        let t = 64usize;
        let source = noise(k as usize * t, 0xBEEF ^ u64::from(k));
        group.bench_with_input(BenchmarkId::from_parameter(k), &source, |b, src| {
            b.iter(|| {
                let mut encoder = SourceBlockEncoder::new(k, t, src).unwrap();
                let mut out = vec![0u8; t];
                encoder.encode_into(esi(k), &mut out).unwrap()
            });
        });
    }
    group.finish();
}

fn repair(c: &mut Criterion) {
    let mut group = c.benchmark_group("repair");
    for &t in &[64usize, 1024] {
        let k = 1000u32;
        let source = noise(k as usize * t, 0xF00D);
        let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
        let mut out = vec![0u8; t];
        encoder.encode_into(esi(k), &mut out).unwrap(); // warm the solve
        group.throughput(criterion::Throughput::Bytes(t as u64));
        group.bench_with_input(BenchmarkId::from_parameter(t), &k, |b, _| {
            let mut next = k + 1;
            b.iter(|| {
                encoder.encode_into(esi(next), &mut out).unwrap();
                next += 1;
            });
        });
    }
    group.finish();
}

fn decode(c: &mut Criterion) {
    let mut group = c.benchmark_group("decode");
    for &k in &[10u32, 100, 1000, 56_403] {
        let t = 64usize;
        let source = noise(k as usize * t, 0x5EED ^ u64::from(k));
        let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
        // Lose 5% of source symbols (at least one), repair the rest.
        let lost = (k / 20).max(1);
        let kept = k - lost;
        group.bench_with_input(BenchmarkId::from_parameter(k), &source, |b, src| {
            b.iter(|| {
                let mut decoder = SourceBlockDecoder::new(k, t).unwrap();
                let mut symbol = vec![0u8; t];
                for esi_value in 0..kept {
                    decoder
                        .push(esi(esi_value), &src[esi_value as usize * t..][..t])
                        .unwrap();
                }
                let mut repair = k;
                while !decoder.is_complete() {
                    encoder.encode_into(esi(repair), &mut symbol).unwrap();
                    decoder.push(esi(repair), &symbol).unwrap();
                    repair += 1;
                }
                assert!(decoder.source_block().is_some());
            });
        });
    }
    group.finish();
}

/// Ingest-only pushes of `K - 1` distinct symbols (no solve can trigger
/// below `K`) under three arrival orders. This isolates the duplicate-
/// detection structure from solve cost; out-of-order arrival is the shape
/// where an ordered index pays for its insertions.
fn ingest(c: &mut Criterion) {
    /// One arrival order: a display name and an arrival-position to-ESI
    /// map over `kept` symbols.
    type Order = (&'static str, fn(usize, usize) -> usize);
    let mut group = c.benchmark_group("ingest");
    let orders: [Order; 3] = [
        ("in_order", |v, _| v),
        ("interleaved", |v, kept| {
            if v % 2 == 0 { kept - v / 2 - 1 } else { v / 2 }
        }),
        ("reversed", |v, kept| kept - v - 1),
    ];
    for &k in &[1000u32, 56_403] {
        let t = 64usize;
        let source = noise(k as usize * t, 0xD00D ^ u64::from(k));
        let kept = k as usize - 1;
        for (name, order) in orders {
            group.throughput(criterion::Throughput::Bytes(kept as u64 * t as u64));
            group.bench_with_input(BenchmarkId::new(name, k), &source, |b, src| {
                b.iter_batched(
                    || SourceBlockDecoder::new(k, t).unwrap(),
                    |mut decoder| {
                        for v in 0..kept {
                            let w = order(v, kept);
                            decoder.push(esi(w as u32), &src[w * t..][..t]).unwrap();
                        }
                        assert_eq!(decoder.received(), kept);
                    },
                    criterion::BatchSize::LargeInput,
                );
            });
        }
    }
    group.finish();
}

criterion_group!(benches, prepare, repair, decode, ingest, object);
criterion_main!(benches);

/// Object-layer benches: encode-side setup for one max-`K` block
/// (contiguous `N = 1` versus sub-blocked `N = 16`) and reassembly of a
/// small completed object (decoder built in excluded setup). Isolates the
/// object copy paths from block coding.
fn object(c: &mut Criterion) {
    let mut group = c.benchmark_group("object");

    // Encode setup: F = 56250*T, single block, T = 64.
    let t = 64usize;
    let f = 56_250 * t;
    let source = noise(f, 0x0B1ECC);
    for n in [1u16, 16] {
        let geometry = Geometry::new(Oti::new(f as u64, t as u16, 1, n, 1).unwrap()).unwrap();
        group.bench_with_input(BenchmarkId::new("encode_setup", n), &source, |b, src| {
            b.iter(|| {
                let encoder = ObjectEncoder::new(geometry.clone(), src).unwrap();
                black_box(&encoder);
            });
        });
    }

    // Reassembly: F = 98*T2, single block, T2 = 1024; the decoder is
    // completed from systematic symbols in setup, the output buffer
    // preallocated there too, so only the scatter is timed.
    let t2 = 1024usize;
    let f2 = 98 * t2;
    let source2 = noise(f2, 0x0B1ECC);
    let sbn0 = SourceBlockNumber::new(0);
    for n in [1u16, 16] {
        let geometry = Geometry::new(Oti::new(f2 as u64, t2 as u16, 1, n, 1).unwrap()).unwrap();
        group.bench_with_input(BenchmarkId::new("reassembly", n), &source2, |b, src| {
            b.iter_batched(
                || {
                    let mut decoder = ObjectDecoder::new(geometry.clone()).unwrap();
                    for v in 0..98u32 {
                        decoder
                            .push(sbn0, esi(v), &src[v as usize * t2..][..t2])
                            .unwrap();
                    }
                    assert!(decoder.is_complete());
                    (decoder, vec![0u8; f2])
                },
                |(decoder, mut out)| {
                    decoder.write_object_into(&mut out).unwrap();
                    black_box(&out);
                },
                criterion::BatchSize::LargeInput,
            );
        });
    }
    group.finish();
}
