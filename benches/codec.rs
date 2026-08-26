//! Encoder preparation, repair throughput, and decode-by-loss benchmarks
//! by `K`. Records land in `BENCHMARKS.md`.

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use raptor_q::{EncodingSymbolId, SourceBlockDecoder, SourceBlockEncoder};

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
    for &k in &[10u32, 100, 1000] {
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

criterion_group!(benches, prepare, repair, decode, ingest);
criterion_main!(benches);
