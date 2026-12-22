//! Cross-implementation RFC 6330 RaptorQ benchmark suite measuring four
//! permissive implementations in one process:
//!
//! 1. `raptor-q` (Rust, MIT)
//! 2. `cberner/raptorq` (`raptorq 2.0.2`, Rust, Apache-2.0)
//! 3. `mstephenholl/graptor-q` (Go, MIT, c-archive, single-threaded)
//! 4. `xssnick/raptorq` (Go, MIT, c-archive, single-threaded)
//!
//! Every case verifies byte-identical repair symbols and exact decoded payload
//! recovery across every measured implementation and execution path before
//! timing.

use core::num::NonZeroU64;
use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use raptor_q::{
    EncodingPlan, EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti,
    SourceBlockDecoder, SourceBlockEncoder, SourceBlockNumber,
};
use raptor_q_native_bench::{
    GraptorqEncoder, XssnickEncoder, graptorq_decode, graptorq_object_decode,
    graptorq_object_encode, graptorq_prepare, xssnick_decode, xssnick_prepare,
};
use wchannel::rng::{Domain, Seed};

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

/// Uniform fixed-weight sampling without replacement via `wchannel` CRN RNG.
/// Drops `max(1, floor(k / 20))` source symbols and returns kept source ESIs.
fn kept_source_esis(k: u32, seed: u64) -> Vec<u32> {
    let lost = (k / 20).max(1) as usize;
    let mut rng = Seed::new(seed)
        .stream(u64::from(k))
        .rng(Domain::PatternSupport);
    let mut dropped = vec![false; k as usize];
    let mut count = 0usize;
    let bound = NonZeroU64::new(u64::from(k)).expect("k > 0");
    while count < lost {
        let idx = rng.below_u64(bound) as usize;
        if !dropped[idx] {
            dropped[idx] = true;
            count += 1;
        }
    }
    (0..k).filter(|&i| !dropped[i as usize]).collect()
}

struct LossBundle {
    our_pkts: Vec<(u32, Vec<u8>)>,
    cberner_pkts: Vec<raptorq::EncodingPacket>,
    flat_esis: Vec<u32>,
    flat_syms: Vec<u8>,
}

fn build_loss_bundle(
    k: u32,
    t: usize,
    source: &[u8],
    seed: u64,
    verify_xssnick: bool,
) -> LossBundle {
    let kept = kept_source_esis(k, seed);
    let lost = k as usize - kept.len();
    let oti =
        raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
    let mut our_enc = SourceBlockEncoder::new(k, t, source).unwrap();
    let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, source);

    let cap = k as usize + 4;
    let mut our_pkts = Vec::with_capacity(cap);
    let mut cberner_pkts = Vec::with_capacity(cap);
    let mut flat_esis = Vec::with_capacity(cap);
    let mut flat_syms = Vec::with_capacity(cap * t);

    for &i in &kept {
        let slice = &source[i as usize * t..(i as usize + 1) * t];
        our_pkts.push((i, slice.to_vec()));
        cberner_pkts.push(raptorq::EncodingPacket::new(
            raptorq::PayloadId::new(0, i),
            slice.to_vec(),
        ));
        flat_esis.push(i);
        flat_syms.extend_from_slice(slice);
    }

    let needed_repairs = (lost + 2) as u32;
    let ref_repairs = ref_enc.repair_packets(0, needed_repairs);
    let mut sym = vec![0u8; t];
    for (idx, rpkt) in ref_repairs.into_iter().enumerate() {
        let repair_esi = k + idx as u32;
        our_enc.encode_into(esi(repair_esi), &mut sym).unwrap();
        assert_eq!(
            sym.as_slice(),
            rpkt.data(),
            "raptor-q vs cberner K={k} T={t}"
        );
        our_pkts.push((repair_esi, sym.clone()));
        flat_esis.push(repair_esi);
        flat_syms.extend_from_slice(&sym);
        cberner_pkts.push(rpkt);
    }

    // Verify all implementations decode identically before timing.
    let mut our_dec = SourceBlockDecoder::new(k, t).unwrap();
    for (id, data) in &our_pkts {
        our_dec.push(esi(*id), data).unwrap();
        if our_dec.is_complete() {
            break;
        }
    }
    assert_eq!(our_dec.source_block(), Some(source));

    let mut ref_dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
    let ref_out = ref_dec
        .decode(cberner_pkts.clone())
        .expect("cberner decode");
    assert_eq!(ref_out.as_slice(), source);

    let mut go_out = vec![0u8; k as usize * t];
    graptorq_decode(k, t, &flat_esis, &flat_syms, &mut go_out);
    assert_eq!(
        go_out.as_slice(),
        source,
        "graptor-q decode mismatch K={k} T={t}"
    );

    if verify_xssnick {
        go_out.fill(0);
        xssnick_decode(k, t, &flat_esis, &flat_syms, &mut go_out);
        assert_eq!(
            go_out.as_slice(),
            source,
            "xssnick decode mismatch K={k} T={t}"
        );
    }

    LossBundle {
        our_pkts,
        cberner_pkts,
        flat_esis,
        flat_syms,
    }
}

/// Build a 100% repair-only decode bundle (`k + 4` repair symbols starting at
/// `ESI = k`), verified across all four implementations.
fn build_repair_only_bundle(k: u32, t: usize, source: &[u8]) -> LossBundle {
    let count = (k + 4) as usize;
    let oti =
        raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
    let mut our_enc = SourceBlockEncoder::new(k, t, source).unwrap();
    let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, source);
    let ref_repairs = ref_enc.repair_packets(0, count as u32);

    let mut our_pkts = Vec::with_capacity(count);
    let mut cberner_pkts = Vec::with_capacity(count);
    let mut flat_esis = Vec::with_capacity(count);
    let mut flat_syms = Vec::with_capacity(count * t);
    let mut sym = vec![0u8; t];
    for (idx, rpkt) in ref_repairs.into_iter().enumerate() {
        let repair_esi = k + idx as u32;
        our_enc.encode_into(esi(repair_esi), &mut sym).unwrap();
        assert_eq!(
            sym.as_slice(),
            rpkt.data(),
            "repair-only mismatch K={k} T={t} ESI={repair_esi}"
        );
        our_pkts.push((repair_esi, sym.clone()));
        flat_esis.push(repair_esi);
        flat_syms.extend_from_slice(&sym);
        cberner_pkts.push(rpkt);
    }

    let mut our_dec = SourceBlockDecoder::new(k, t).unwrap();
    for (id, data) in &our_pkts {
        our_dec.push(esi(*id), data).unwrap();
        if our_dec.is_complete() {
            break;
        }
    }
    assert_eq!(our_dec.source_block(), Some(source));

    let mut ref_dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
    let ref_out = ref_dec
        .decode(cberner_pkts.clone())
        .expect("cberner repair-only decode");
    assert_eq!(ref_out.as_slice(), source);

    let mut go_out = vec![0u8; k as usize * t];
    graptorq_decode(k, t, &flat_esis, &flat_syms, &mut go_out);
    assert_eq!(
        go_out.as_slice(),
        source,
        "graptor-q repair-only decode mismatch K={k} T={t}"
    );

    go_out.fill(0);
    xssnick_decode(k, t, &flat_esis, &flat_syms, &mut go_out);
    assert_eq!(
        go_out.as_slice(),
        source,
        "xssnick repair-only decode mismatch K={k} T={t}"
    );

    LossBundle {
        our_pkts,
        cberner_pkts,
        flat_esis,
        flat_syms,
    }
}

/// Verify every prepare execution path produces byte-identical repair `ESI = k`.
fn verify_prepare_paths(
    k: u32,
    t: usize,
    source: &[u8],
    oti: &raptorq::ObjectTransmissionInformation,
    our_plan: &EncodingPlan,
    cb_plan: &raptorq::SourceBlockEncodingPlan,
    verify_xssnick: bool,
) {
    let mut expected = vec![0u8; t];
    SourceBlockEncoder::new(k, t, source)
        .unwrap()
        .encode_into(esi(k), &mut expected)
        .unwrap();

    let mut planned_out = vec![0u8; t];
    SourceBlockEncoder::with_plan(our_plan, t, source)
        .unwrap()
        .encode_into(esi(k), &mut planned_out)
        .unwrap();
    assert_eq!(
        planned_out, expected,
        "raptor-q explicit-plan repair mismatch K={k} T={t}"
    );

    let cb_cached = raptorq::SourceBlockEncoder::new(0, oti, source).repair_packets(0, 1);
    assert_eq!(
        expected.as_slice(),
        cb_cached[0].data(),
        "cberner cached repair mismatch K={k} T={t}"
    );

    let cb_explicit = raptorq::SourceBlockEncoder::with_encoding_plan(0, oti, source, cb_plan)
        .repair_packets(0, 1);
    assert_eq!(
        expected.as_slice(),
        cb_explicit[0].data(),
        "cberner explicit-plan repair mismatch K={k} T={t}"
    );

    let cb_fresh_plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);
    let cb_cold = raptorq::SourceBlockEncoder::with_encoding_plan(0, oti, source, &cb_fresh_plan)
        .repair_packets(0, 1);
    assert_eq!(
        expected.as_slice(),
        cb_cold[0].data(),
        "cberner cold repair mismatch K={k} T={t}"
    );

    let mut go_check = vec![0u8; t];
    graptorq_prepare(k, t, source, &mut go_check, false);
    assert_eq!(
        expected, go_check,
        "graptor-q cold repair mismatch K={k} T={t}"
    );

    go_check.fill(0);
    graptorq_prepare(k, t, source, &mut go_check, true);
    assert_eq!(
        expected, go_check,
        "graptor-q cached repair mismatch K={k} T={t}"
    );

    if verify_xssnick {
        go_check.fill(0);
        xssnick_prepare(k, t, source, &mut go_check);
        assert_eq!(expected, go_check, "xssnick repair mismatch K={k} T={t}");
    }
}

fn plan_build(c: &mut Criterion) {
    let mut group = c.benchmark_group("plan_build");
    for &k in &[10u32, 100, 1000, 56_403] {
        if k >= 56_403 {
            group.sample_size(10);
            group.warm_up_time(Duration::from_secs(2));
            group.measurement_time(Duration::from_secs(6));
        } else {
            group.sample_size(30);
            group.warm_up_time(Duration::from_secs(1));
            group.measurement_time(Duration::from_millis(1500));
        }

        // Pre-verify both standalone plans produce identical repair ESI = k.
        let t = 64usize;
        let source = noise(k as usize * t, 0x91A4 ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let our_plan = EncodingPlan::new(k).unwrap();
        let cb_plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);
        let mut out = vec![0u8; t];
        SourceBlockEncoder::with_plan(&our_plan, t, &source)
            .unwrap()
            .encode_into(esi(k), &mut out)
            .unwrap();
        let cb_rep = raptorq::SourceBlockEncoder::with_encoding_plan(0, &oti, &source, &cb_plan)
            .repair_packets(0, 1);
        assert_eq!(
            out.as_slice(),
            cb_rep[0].data(),
            "plan_build repair mismatch K={k}"
        );

        group.bench_with_input(BenchmarkId::new("raptor_q", k), &k, |b, &k| {
            b.iter(|| black_box(EncodingPlan::new(black_box(k)).unwrap()));
        });

        group.bench_with_input(BenchmarkId::new("cberner", k), &k, |b, &k| {
            b.iter(|| {
                black_box(raptorq::SourceBlockEncodingPlan::generate(black_box(
                    k as u16,
                )))
            });
        });
    }
    group.finish();
}

fn bench_prepare_group(c: &mut Criterion, name: &str, t: usize, ks: &[u32], seed_tag: u64) {
    let mut group = c.benchmark_group(name);
    for &k in ks {
        if k >= 56_403 {
            group.sample_size(10);
            group.warm_up_time(Duration::from_secs(2));
            group.measurement_time(Duration::from_secs(6));
        } else {
            group.sample_size(30);
            group.warm_up_time(Duration::from_secs(1));
            group.measurement_time(Duration::from_millis(1500));
        }
        let source = noise(k as usize * t, seed_tag ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let our_plan = EncodingPlan::new(k).unwrap();
        let cb_plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);
        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        verify_prepare_paths(k, t, &source, &oti, &our_plan, &cb_plan, k <= 1000);

        group.bench_with_input(BenchmarkId::new("raptor_q", k), &source, |b, src| {
            let mut out = vec![0u8; t];
            b.iter(|| {
                let mut enc = SourceBlockEncoder::new(k, t, black_box(src)).unwrap();
                enc.encode_into(esi(k), &mut out).unwrap();
                black_box(&out);
            });
        });

        group.bench_with_input(
            BenchmarkId::new("raptor_q_explicit_plan", k),
            &source,
            |b, src| {
                let mut out = vec![0u8; t];
                b.iter(|| {
                    let mut enc =
                        SourceBlockEncoder::with_plan(&our_plan, t, black_box(src)).unwrap();
                    enc.encode_into(esi(k), &mut out).unwrap();
                    black_box(&out);
                });
            },
        );

        group.bench_with_input(BenchmarkId::new("cberner_cold", k), &source, |b, src| {
            b.iter(|| {
                let plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);
                let enc =
                    raptorq::SourceBlockEncoder::with_encoding_plan(0, &oti, black_box(src), &plan);
                black_box(enc.repair_packets(0, 1));
            });
        });

        group.bench_with_input(
            BenchmarkId::new("cberner_explicit_plan", k),
            &source,
            |b, src| {
                b.iter(|| {
                    let enc = raptorq::SourceBlockEncoder::with_encoding_plan(
                        0,
                        &oti,
                        black_box(src),
                        &cb_plan,
                    );
                    black_box(enc.repair_packets(0, 1));
                });
            },
        );

        group.bench_with_input(BenchmarkId::new("cberner_cached", k), &source, |b, src| {
            b.iter(|| {
                let enc = raptorq::SourceBlockEncoder::new(0, &oti, black_box(src));
                black_box(enc.repair_packets(0, 1));
            });
        });

        group.bench_with_input(BenchmarkId::new("graptor_q_cold", k), &source, |b, src| {
            let mut out = vec![0u8; t];
            b.iter(|| {
                graptorq_prepare(k, t, black_box(src), &mut out, false);
                black_box(&out);
            });
        });

        group.bench_with_input(
            BenchmarkId::new("graptor_q_cached", k),
            &source,
            |b, src| {
                let mut out = vec![0u8; t];
                graptorq_prepare(k, t, src, &mut out, true);
                b.iter(|| {
                    graptorq_prepare(k, t, black_box(src), &mut out, true);
                    black_box(&out);
                });
            },
        );

        if k <= 1000 {
            group.bench_with_input(BenchmarkId::new("xssnick", k), &source, |b, src| {
                let mut out = vec![0u8; t];
                b.iter(|| {
                    xssnick_prepare(k, t, black_box(src), &mut out);
                    black_box(&out);
                });
            });
        }
    }
    group.finish();
}

fn prepare_t64(c: &mut Criterion) {
    bench_prepare_group(c, "prepare_t64", 64, &[10, 100, 1000, 56_403], 0xBEEF);
}

fn prepare_t1024(c: &mut Criterion) {
    bench_prepare_group(c, "prepare_t1024", 1024, &[10, 100, 1000], 0xCAFE);
}

fn repair_batch64(c: &mut Criterion) {
    let mut group = c.benchmark_group("repair_batch64");
    group.sample_size(40);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_millis(1500));
    let k = 1000u32;
    let batch = 64u32;
    for &t in &[64usize, 1024] {
        let source = noise(k as usize * t, 0xF00D ^ t as u64);
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);

        let mut our_enc = SourceBlockEncoder::new(k, t, &source).unwrap();
        let mut sym = vec![0u8; t];
        our_enc.encode_into(esi(k), &mut sym).unwrap();
        let cb_enc = raptorq::SourceBlockEncoder::new(0, &oti, &source);
        let gq_enc = GraptorqEncoder::new(k, t, &source);
        let xs_enc = XssnickEncoder::new(k, t, &source);

        // Pre-verify both the initial batch (offset 1) and a high-ESI batch
        // within the timed 20-bit masked range match byte for byte across all four.
        for &offset in &[1u32, 0x0008_0001] {
            let mut expected_batch = vec![0u8; batch as usize * t];
            for (i, dst) in expected_batch.chunks_exact_mut(t).enumerate() {
                our_enc
                    .encode_into(esi(k + offset + i as u32), dst)
                    .unwrap();
            }
            let cb_check = cb_enc.repair_packets(offset, batch);
            for (i, p) in cb_check.iter().enumerate() {
                assert_eq!(
                    &expected_batch[i * t..(i + 1) * t],
                    p.data(),
                    "cberner repair batch mismatch T={t} offset={offset}"
                );
            }
            let mut go_batch = vec![0u8; batch as usize * t];
            gq_enc.repairs(k + offset, batch, &mut go_batch);
            assert_eq!(
                expected_batch, go_batch,
                "graptor-q repair batch mismatch T={t} offset={offset}"
            );
            go_batch.fill(0);
            xs_enc.repairs(k + offset, batch, &mut go_batch);
            assert_eq!(
                expected_batch, go_batch,
                "xssnick repair batch mismatch T={t} offset={offset}"
            );
        }

        group.throughput(Throughput::Bytes(u64::from(batch) * t as u64));

        // 1. Buffered repair: preallocated 64 * T working set (apples-to-apples with Go).
        group.bench_with_input(BenchmarkId::new("raptor_q_buffered", t), &t, |b, _| {
            let mut next = 1u32;
            let mut out = vec![0u8; batch as usize * t];
            b.iter(|| {
                for (i, dst) in out.chunks_exact_mut(t).enumerate() {
                    our_enc.encode_into(esi(k + next + i as u32), dst).unwrap();
                }
                black_box(&out);
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        // 2. Streaming repair: reuse one T-byte scratch buffer across all 64 symbols.
        group.bench_with_input(BenchmarkId::new("raptor_q_streaming", t), &t, |b, _| {
            let mut next = 1u32;
            let mut out = vec![0u8; t];
            b.iter(|| {
                for i in 0..batch {
                    our_enc.encode_into(esi(k + next + i), &mut out).unwrap();
                    black_box(&out);
                }
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        // 3. Owned-packet repair: allocate 64 independent Vec<u8> buffers per batch
        //    (apples-to-apples allocation & retention footprint with cberner::repair_packets).
        group.bench_with_input(BenchmarkId::new("raptor_q_owned", t), &t, |b, _| {
            let mut next = 1u32;
            b.iter(|| {
                let mut pkts = Vec::with_capacity(batch as usize);
                for i in 0..batch {
                    let id = esi(k + next + i);
                    let mut buf = vec![0u8; t];
                    our_enc.encode_into(id, &mut buf).unwrap();
                    pkts.push((id, buf));
                }
                black_box(pkts);
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        group.bench_with_input(BenchmarkId::new("cberner", t), &t, |b, _| {
            let mut next = 1u32;
            b.iter(|| {
                black_box(cb_enc.repair_packets(next, batch));
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        group.bench_with_input(BenchmarkId::new("graptor_q", t), &t, |b, _| {
            let mut next = 1u32;
            let mut out = vec![0u8; batch as usize * t];
            b.iter(|| {
                gq_enc.repairs(k + next, batch, &mut out);
                black_box(&out);
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        group.bench_with_input(BenchmarkId::new("xssnick", t), &t, |b, _| {
            let mut next = 1u32;
            let mut out = vec![0u8; batch as usize * t];
            b.iter(|| {
                xs_enc.repairs(k + next, batch, &mut out);
                black_box(&out);
                next = (next + batch) & 0x000F_FFFF;
            });
        });
    }
    group.finish();
}

fn decode_0pct_t1024(c: &mut Criterion) {
    let mut group = c.benchmark_group("decode_0pct_t1024");
    group.sample_size(30);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_millis(1500));
    let t = 1024usize;
    for &k in &[100u32, 1000] {
        let source = noise(k as usize * t, 0x0000_D000 ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let scattered_pkts: Vec<(u32, Vec<u8>)> = (0..k)
            .map(|i| (i, source[i as usize * t..(i as usize + 1) * t].to_vec()))
            .collect();
        let cb_pkts: Vec<raptorq::EncodingPacket> = (0..k)
            .map(|i| {
                raptorq::EncodingPacket::new(
                    raptorq::PayloadId::new(0, i),
                    source[i as usize * t..(i as usize + 1) * t].to_vec(),
                )
            })
            .collect();
        let flat_esis: Vec<u32> = (0..k).collect();

        // Pre-verify every decoder and input layout recovers exact source bytes.
        let mut our_dec = SourceBlockDecoder::new(k, t).unwrap();
        for i in 0..k {
            our_dec
                .push(esi(i), &source[i as usize * t..(i as usize + 1) * t])
                .unwrap();
        }
        assert_eq!(our_dec.source_block(), Some(source.as_slice()));

        let mut our_scat = SourceBlockDecoder::new(k, t).unwrap();
        for (id, data) in &scattered_pkts {
            our_scat.push(esi(*id), data).unwrap();
        }
        assert_eq!(our_scat.source_block(), Some(source.as_slice()));

        let mut cb_dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
        let cb_out = cb_dec.decode(cb_pkts.clone()).expect("cberner 0% decode");
        assert_eq!(cb_out.as_slice(), source.as_slice());

        let mut go_out = vec![0u8; k as usize * t];
        graptorq_decode(k, t, &flat_esis, &source, &mut go_out);
        assert_eq!(go_out, source);
        go_out.fill(0);
        xssnick_decode(k, t, &flat_esis, &source, &mut go_out);
        assert_eq!(go_out, source);

        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        // Borrowed slices from one contiguous buffer.
        group.bench_with_input(BenchmarkId::new("raptor_q", k), &source, |b, src| {
            b.iter(|| {
                let mut dec = SourceBlockDecoder::new(k, t).unwrap();
                for i in 0..k {
                    dec.push(esi(i), &src[i as usize * t..(i as usize + 1) * t])
                        .unwrap();
                }
                black_box(dec.source_block().expect("complete"));
            });
        });

        // Borrowed slices from separately heap-allocated packet buffers (matched memory layout).
        group.bench_with_input(
            BenchmarkId::new("raptor_q_scattered", k),
            &scattered_pkts,
            |b, pkts| {
                b.iter(|| {
                    let mut dec = SourceBlockDecoder::new(k, t).unwrap();
                    for (id, data) in pkts {
                        dec.push(esi(*id), data).unwrap();
                    }
                    black_box(dec.source_block().expect("complete"));
                });
            },
        );

        // Owned packet handoff: input cloning excluded via BatchSize::PerIteration.
        group.bench_with_input(BenchmarkId::new("cberner_owned", k), &cb_pkts, |b, pkts| {
            b.iter_batched(
                || pkts.clone(),
                |packets| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(packets).expect("complete"));
                },
                BatchSize::PerIteration,
            );
        });

        // Cloned packets inside timer (caller retains packet copies).
        group.bench_with_input(
            BenchmarkId::new("cberner_cloned", k),
            &cb_pkts,
            |b, pkts| {
                b.iter(|| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(pkts.iter().cloned()).expect("complete"));
                });
            },
        );

        group.bench_with_input(BenchmarkId::new("graptor_q", k), &source, |b, src| {
            let mut out = vec![0u8; k as usize * t];
            b.iter(|| {
                graptorq_decode(k, t, &flat_esis, black_box(src), &mut out);
                black_box(&out);
            });
        });

        group.bench_with_input(BenchmarkId::new("xssnick", k), &source, |b, src| {
            let mut out = vec![0u8; k as usize * t];
            b.iter(|| {
                xssnick_decode(k, t, &flat_esis, black_box(src), &mut out);
                black_box(&out);
            });
        });
    }
    group.finish();
}

fn bench_decode_5pct_group(
    c: &mut Criterion,
    name: &str,
    t: usize,
    ks: &[u32],
    data_seed: u64,
    loss_seed: u64,
) {
    let mut group = c.benchmark_group(name);
    for &k in ks {
        if k >= 56_403 {
            group.sample_size(10);
            group.warm_up_time(Duration::from_secs(2));
            group.measurement_time(Duration::from_secs(6));
        } else {
            group.sample_size(30);
            group.warm_up_time(Duration::from_secs(1));
            group.measurement_time(Duration::from_millis(1500));
        }
        let source = noise(k as usize * t, data_seed ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let bundle = build_loss_bundle(k, t, &source, loss_seed ^ u64::from(k), k <= 1000);
        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        group.bench_with_input(BenchmarkId::new("raptor_q", k), &bundle, |b, bnd| {
            b.iter(|| {
                let mut dec = SourceBlockDecoder::new(k, t).unwrap();
                for (id, data) in &bnd.our_pkts {
                    dec.push(esi(*id), data).unwrap();
                    if dec.is_complete() {
                        break;
                    }
                }
                black_box(dec.source_block().expect("complete"));
            });
        });

        group.bench_with_input(BenchmarkId::new("cberner_owned", k), &bundle, |b, bnd| {
            b.iter_batched(
                || bnd.cberner_pkts.clone(),
                |packets| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(packets).expect("complete"));
                },
                BatchSize::PerIteration,
            );
        });

        group.bench_with_input(BenchmarkId::new("cberner_cloned", k), &bundle, |b, bnd| {
            b.iter(|| {
                let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                black_box(
                    dec.decode(bnd.cberner_pkts.iter().cloned())
                        .expect("complete"),
                );
            });
        });

        group.bench_with_input(BenchmarkId::new("graptor_q", k), &bundle, |b, bnd| {
            let mut out = vec![0u8; k as usize * t];
            b.iter(|| {
                graptorq_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut out);
                black_box(&out);
            });
        });

        if k <= 1000 {
            group.bench_with_input(BenchmarkId::new("xssnick", k), &bundle, |b, bnd| {
                let mut out = vec![0u8; k as usize * t];
                b.iter(|| {
                    xssnick_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut out);
                    black_box(&out);
                });
            });
        }
    }
    group.finish();
}

fn decode_5pct_t64(c: &mut Criterion) {
    bench_decode_5pct_group(
        c,
        "decode_5pct_t64",
        64,
        &[10, 100, 1000, 56_403],
        0x5EED,
        0x5105_0000,
    );
}

fn decode_5pct_t1024(c: &mut Criterion) {
    bench_decode_5pct_group(
        c,
        "decode_5pct_t1024",
        1024,
        &[100, 1000],
        0x5EED_1024,
        0x5105_1024,
    );
}

fn object_8x100_t1024(c: &mut Criterion) {
    let mut group = c.benchmark_group("object_8x100_t1024");
    group.sample_size(25);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_millis(1500));
    let z = 8u8;
    let k = 100u32;
    let t = 1024usize;
    let f = u64::from(z) * u64::from(k) * t as u64;
    let object = noise(f as usize, 0x0B1E_C708);
    let our_oti = Oti::new(f, t as u16, z, 1, 1).unwrap();
    let geo = Geometry::new(our_oti).unwrap();
    let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t as u16, z, 1, 1);

    // Pre-verify byte-identical repairs across raptor-q, cberner, and graptor-q.
    let mut expected_repairs = vec![0u8; usize::from(z) * t];
    {
        let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        for (sbn, dst) in expected_repairs.chunks_exact_mut(t).enumerate() {
            enc.encode_into(SourceBlockNumber::new(sbn as u8), esi(k), dst)
                .unwrap();
        }
    }
    let cb_enc_check = raptorq::Encoder::new(&object, ref_oti);
    for (sbn, block) in cb_enc_check.get_block_encoders().iter().enumerate() {
        let rep = block.repair_packets(0, 1);
        assert_eq!(
            rep[0].data(),
            &expected_repairs[sbn * t..(sbn + 1) * t],
            "cberner object repair mismatch sbn={sbn}"
        );
    }
    let mut gq_repairs = vec![0u8; usize::from(z) * t];
    graptorq_object_encode(z, k, t, &object, &mut gq_repairs);
    assert_eq!(
        expected_repairs, gq_repairs,
        "graptor-q object repair mismatch"
    );

    group.throughput(Throughput::Bytes(f));

    // Preallocated Z * T repair buffer matching graptor-q output retention.
    group.bench_with_input(BenchmarkId::new("encode", "raptor_q"), &object, |b, obj| {
        let mut out = vec![0u8; usize::from(z) * t];
        b.iter(|| {
            let mut enc = ObjectEncoder::new(geo.clone(), black_box(obj)).unwrap();
            for (sbn, dst) in out.chunks_exact_mut(t).enumerate() {
                enc.encode_into(SourceBlockNumber::new(sbn as u8), esi(k), dst)
                    .unwrap();
            }
            black_box(&out);
        });
    });

    group.bench_with_input(BenchmarkId::new("encode", "cberner"), &object, |b, obj| {
        b.iter(|| {
            let enc = raptorq::Encoder::new(black_box(obj), ref_oti);
            for block in enc.get_block_encoders() {
                black_box(block.repair_packets(0, 1));
            }
        });
    });

    group.bench_with_input(
        BenchmarkId::new("encode", "graptor_q"),
        &object,
        |b, obj| {
            let mut out = vec![0u8; usize::from(z) * t];
            b.iter(|| {
                graptorq_object_encode(z, k, t, black_box(obj), &mut out);
                black_box(&out);
            });
        },
    );

    // Multi-block 5% loss decode bundle.
    let mut all_our = Vec::new();
    let mut all_cb = Vec::new();
    let mut all_sbns = Vec::new();
    let mut all_esis = Vec::new();
    let mut all_syms = Vec::new();
    for sbn in 0..z {
        let off = usize::from(sbn) * k as usize * t;
        let blk = &object[off..off + k as usize * t];
        let bnd = build_loss_bundle(k, t, blk, 0x8000 + u64::from(sbn), false);
        for (id, data) in bnd.our_pkts {
            all_our.push((SourceBlockNumber::new(sbn), esi(id), data));
        }
        for rp in bnd.cberner_pkts {
            all_cb.push(raptorq::EncodingPacket::new(
                raptorq::PayloadId::new(sbn, rp.payload_id().encoding_symbol_id()),
                rp.data().to_vec(),
            ));
        }
        all_sbns.extend(core::iter::repeat_n(sbn, bnd.flat_esis.len()));
        all_esis.extend_from_slice(&bnd.flat_esis);
        all_syms.extend_from_slice(&bnd.flat_syms);
    }

    // Verify all three object decoders recover exact object bytes before timing.
    {
        let mut our_obj = vec![0u8; f as usize];
        let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
        for (sbn, id, data) in &all_our {
            let _ = dec.push(*sbn, *id, data).unwrap();
        }
        dec.write_object_into(&mut our_obj).unwrap();
        assert_eq!(our_obj, object, "raptor-q object decode mismatch");
    }
    {
        let mut dec = raptorq::Decoder::new(ref_oti);
        let cb_obj = all_cb
            .clone()
            .into_iter()
            .find_map(|p| dec.decode(p))
            .expect("cberner object decode verification failed");
        assert_eq!(cb_obj, object, "cberner object decode mismatch");
    }
    let mut go_obj = vec![0u8; f as usize];
    graptorq_object_decode(z, k, t, &all_sbns, &all_esis, &all_syms, &mut go_obj);
    assert_eq!(go_obj, object, "graptor-q object decode mismatch");

    group.bench_with_input(
        BenchmarkId::new("decode_5pct", "raptor_q"),
        &all_our,
        |b, pkts| {
            let mut recovered = vec![0u8; f as usize];
            b.iter(|| {
                let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
                for (sbn, id, data) in pkts {
                    let _ = dec.push(*sbn, *id, data).unwrap();
                }
                dec.write_object_into(&mut recovered).unwrap();
                black_box(&recovered);
            });
        },
    );

    group.bench_with_input(
        BenchmarkId::new("decode_5pct", "cberner_owned"),
        &all_cb,
        |b, pkts| {
            b.iter_batched(
                || pkts.clone(),
                |packets| {
                    let mut dec = raptorq::Decoder::new(ref_oti);
                    let recovered = packets
                        .into_iter()
                        .find_map(|p| dec.decode(p))
                        .expect("cberner object decode failed");
                    black_box(recovered);
                },
                BatchSize::PerIteration,
            );
        },
    );

    group.bench_with_input(
        BenchmarkId::new("decode_5pct", "cberner_cloned"),
        &all_cb,
        |b, pkts| {
            b.iter(|| {
                let mut dec = raptorq::Decoder::new(ref_oti);
                let recovered = pkts
                    .iter()
                    .find_map(|p| dec.decode(p.clone()))
                    .expect("cberner object decode failed");
                black_box(recovered);
            });
        },
    );

    group.bench_with_input(
        BenchmarkId::new("decode_5pct", "graptor_q"),
        &all_syms,
        |b, syms| {
            let mut recovered = vec![0u8; f as usize];
            b.iter(|| {
                graptorq_object_decode(z, k, t, &all_sbns, &all_esis, syms, &mut recovered);
                black_box(&recovered);
            });
        },
    );

    group.finish();
}

/// Upstream `cberner/raptorq` reference symbol size (`T = 1,280 B`, matching
/// `raptorq 2.0.2`'s `roundtrip_benchmark.rs` / `encode_benchmark.rs`).
fn t1280_encode(c: &mut Criterion) {
    bench_prepare_group(c, "t1280_encode", 1280, &[10, 100, 1000], 0x1280_E4C0);
}

/// Upstream `cberner/raptorq` repair-only decode workload (`T = 1,280 B`,
/// `K + 4` repair symbols starting at `ESI = K`).
fn t1280_decode_repair_only(c: &mut Criterion) {
    let mut group = c.benchmark_group("t1280_decode_repair_only");
    group.sample_size(30);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_millis(1500));
    let t = 1280usize;
    for &k in &[10u32, 100, 1000] {
        let source = noise(k as usize * t, 0x1280_DEC0 ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let bundle = build_repair_only_bundle(k, t, &source);
        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        group.bench_with_input(BenchmarkId::new("raptor_q", k), &bundle, |b, bnd| {
            b.iter(|| {
                let mut dec = SourceBlockDecoder::new(k, t).unwrap();
                for (id, data) in &bnd.our_pkts {
                    dec.push(esi(*id), data).unwrap();
                    if dec.is_complete() {
                        break;
                    }
                }
                black_box(dec.source_block().expect("complete"));
            });
        });

        group.bench_with_input(BenchmarkId::new("cberner_owned", k), &bundle, |b, bnd| {
            b.iter_batched(
                || bnd.cberner_pkts.clone(),
                |packets| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(packets).expect("complete"));
                },
                BatchSize::PerIteration,
            );
        });

        group.bench_with_input(BenchmarkId::new("cberner_cloned", k), &bundle, |b, bnd| {
            b.iter(|| {
                let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                black_box(
                    dec.decode(bnd.cberner_pkts.iter().cloned())
                        .expect("complete"),
                );
            });
        });

        group.bench_with_input(BenchmarkId::new("graptor_q", k), &bundle, |b, bnd| {
            let mut out = vec![0u8; k as usize * t];
            b.iter(|| {
                graptorq_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut out);
                black_box(&out);
            });
        });

        group.bench_with_input(BenchmarkId::new("xssnick", k), &bundle, |b, bnd| {
            let mut out = vec![0u8; k as usize * t];
            b.iter(|| {
                xssnick_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut out);
                black_box(&out);
            });
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    plan_build,
    prepare_t64,
    prepare_t1024,
    repair_batch64,
    decode_0pct_t1024,
    decode_5pct_t64,
    decode_5pct_t1024,
    object_8x100_t1024,
    t1280_encode,
    t1280_decode_repair_only,
);
criterion_main!(benches);
