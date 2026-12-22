//! Matched head-to-head benchmarks of `raptor-q` against `cberner/raptorq`
//! (`raptorq = "2.0.2"`) on identical RFC 6330 workloads.
//!
//! Every case verifies byte-identical repair symbols and recovered payloads
//! across every measured execution path before timing. Uniform fixed-weight
//! erasure patterns come from `wchannel` deterministic CRN sampling.

use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use raptor_q::{
    EncodingPlan, EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti,
    SourceBlockDecoder, SourceBlockEncoder, SourceBlockNumber,
};
use wchannel::pattern::PatternSampler;
use wchannel::rng::{Domain, Seed};

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut out = vec![0u8; len];
    Seed::new(seed)
        .stream(0)
        .rng(Domain::Source)
        .fill_bytes(&mut out);
    out
}

fn esi(v: u32) -> EncodingSymbolId {
    EncodingSymbolId::new(v).expect("24-bit ESI")
}

/// Uniform fixed-weight sampling without replacement via `wchannel::pattern::PatternSampler`.
/// Returns sorted kept source ESIs (length `k - max(1, floor(k / 20))`).
fn kept_source_esis(k: u32, seed: u64) -> Vec<u32> {
    let lost = (k / 20).max(1) as usize;
    let mut dropped = vec![false; k as usize];
    for pos in PatternSampler::new(Seed::new(seed).stream(u64::from(k))).support(k as usize, lost) {
        dropped[pos] = true;
    }
    (0..k).filter(|&i| !dropped[i as usize]).collect()
}

/// Pre-encoded symbol list `(esi, bytes)` sufficient to decode a block at
/// nominal 5% uniform fixed-weight erasure, verified byte-for-byte identical
/// between `raptor-q` and `raptorq 2.0.2`.
fn build_loss_packets(
    k: u32,
    t: usize,
    source: &[u8],
    seed: u64,
) -> (Vec<(u32, Vec<u8>)>, Vec<raptorq::EncodingPacket>) {
    let kept = kept_source_esis(k, seed);
    let lost = k as usize - kept.len();
    let oti =
        raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
    let mut our_enc = SourceBlockEncoder::new(k, t, source).unwrap();
    let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, source);

    let mut our_pkts = Vec::with_capacity(k as usize + 4);
    let mut ref_pkts = Vec::with_capacity(k as usize + 4);
    for &i in &kept {
        let slice = &source[i as usize * t..(i as usize + 1) * t];
        our_pkts.push((i, slice.to_vec()));
        ref_pkts.push(raptorq::EncodingPacket::new(
            raptorq::PayloadId::new(0, i),
            slice.to_vec(),
        ));
    }

    // Generate enough repairs so both decoders reliably complete (lost + 2).
    let needed_repairs = (lost + 2) as u32;
    let ref_repairs = ref_enc.repair_packets(0, needed_repairs);
    let mut sym = vec![0u8; t];
    for (idx, rpkt) in ref_repairs.into_iter().enumerate() {
        let repair_esi = k + idx as u32;
        our_enc.encode_into(esi(repair_esi), &mut sym).unwrap();
        assert_eq!(
            sym.as_slice(),
            rpkt.data(),
            "cross-check mismatch K={k} T={t} ESI={repair_esi}"
        );
        our_pkts.push((repair_esi, sym.clone()));
        ref_pkts.push(rpkt);
    }

    // Verify both decoders recover the exact source block before timing.
    let mut our_dec = SourceBlockDecoder::new(k, t).unwrap();
    for (id, data) in &our_pkts {
        our_dec.push(esi(*id), data).unwrap();
        if our_dec.is_complete() {
            break;
        }
    }
    assert_eq!(our_dec.source_block(), Some(source));

    let mut ref_dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
    let ref_out = ref_dec.decode(ref_pkts.clone()).expect("raptorq decode");
    assert_eq!(ref_out.as_slice(), source);

    (our_pkts, ref_pkts)
}

fn plan_build(c: &mut Criterion) {
    let mut group = c.benchmark_group("plan_build");
    for &k in &[10u32, 100, 1000, 56_403] {
        if k >= 56_403 {
            group.sample_size(10);
            group.measurement_time(Duration::from_secs(8));
        } else {
            group.sample_size(40);
            group.measurement_time(Duration::from_secs(2));
        }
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

fn bench_prepare(c: &mut Criterion, name: &str, t: usize, ks: &[u32], seed: u64) {
    let mut group = c.benchmark_group(name);
    for &k in ks {
        if k >= 56_403 {
            group.sample_size(10);
            group.measurement_time(Duration::from_secs(10));
        } else {
            group.sample_size(40);
            group.measurement_time(Duration::from_secs(2));
        }
        let source = noise(k as usize * t, seed ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        let plan = EncodingPlan::new(k).unwrap();
        let cb_plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);

        // Pre-verify identical first repair symbol across all execution paths.
        let mut check_out = vec![0u8; t];
        SourceBlockEncoder::new(k, t, &source)
            .unwrap()
            .encode_into(esi(k), &mut check_out)
            .unwrap();
        let mut check_planned_out = vec![0u8; t];
        SourceBlockEncoder::with_plan(&plan, t, &source)
            .unwrap()
            .encode_into(esi(k), &mut check_planned_out)
            .unwrap();
        assert_eq!(check_planned_out, check_out);
        assert_eq!(
            check_out.as_slice(),
            raptorq::SourceBlockEncoder::new(0, &oti, &source).repair_packets(0, 1)[0].data()
        );
        assert_eq!(
            check_out.as_slice(),
            raptorq::SourceBlockEncoder::with_encoding_plan(0, &oti, &source, &cb_plan)
                .repair_packets(0, 1)[0]
                .data()
        );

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
                    let mut enc = SourceBlockEncoder::with_plan(&plan, t, black_box(src)).unwrap();
                    enc.encode_into(esi(k), &mut out).unwrap();
                    black_box(&out);
                });
            },
        );

        group.bench_with_input(BenchmarkId::new("cberner_cold", k), &source, |b, src| {
            b.iter(|| {
                let fresh = raptorq::SourceBlockEncodingPlan::generate(k as u16);
                let enc = raptorq::SourceBlockEncoder::with_encoding_plan(
                    0,
                    &oti,
                    black_box(src),
                    &fresh,
                );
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
    }
    group.finish();
}

fn prepare_t64(c: &mut Criterion) {
    bench_prepare(c, "prepare_t64", 64, &[10, 100, 1000, 56_403], 0xBEEF);
}

fn prepare_t1024(c: &mut Criterion) {
    bench_prepare(c, "prepare_t1024", 1024, &[10, 100, 1000], 0xCAFE);
}

fn repair(c: &mut Criterion) {
    let mut group = c.benchmark_group("repair_batch64");
    group.sample_size(50);
    group.measurement_time(Duration::from_secs(2));
    let k = 1000u32;
    let batch = 64u32;
    for &t in &[64usize, 1024] {
        let source = noise(k as usize * t, 0xF00D ^ t as u64);
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let mut our_enc = SourceBlockEncoder::new(k, t, &source).unwrap();
        let mut out = vec![0u8; t];
        our_enc.encode_into(esi(k), &mut out).unwrap();
        let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, &source);

        for &offset in &[1u32, 0x0008_0001] {
            let ref_check = ref_enc.repair_packets(offset, batch);
            for (i, p) in ref_check.iter().enumerate() {
                our_enc
                    .encode_into(esi(k + offset + i as u32), &mut out)
                    .unwrap();
                assert_eq!(out.as_slice(), p.data());
            }
        }

        group.throughput(Throughput::Bytes(u64::from(batch) * t as u64));

        group.bench_with_input(BenchmarkId::new("raptor_q_buffered", t), &t, |b, _| {
            let mut next = 1u32;
            let mut full = vec![0u8; batch as usize * t];
            b.iter(|| {
                for (i, dst) in full.chunks_exact_mut(t).enumerate() {
                    our_enc.encode_into(esi(k + next + i as u32), dst).unwrap();
                }
                black_box(&full);
                next = (next + batch) & 0x000F_FFFF;
            });
        });

        group.bench_with_input(BenchmarkId::new("raptor_q_streaming", t), &t, |b, _| {
            let mut next = 1u32;
            b.iter(|| {
                for i in 0..batch {
                    our_enc.encode_into(esi(k + next + i), &mut out).unwrap();
                    black_box(&out);
                }
                next = (next + batch) & 0x000F_FFFF;
            });
        });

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
                let pkts = ref_enc.repair_packets(next, batch);
                black_box(pkts);
                next = (next + batch) & 0x000F_FFFF;
            });
        });
    }
    group.finish();
}

fn decode_0pct(c: &mut Criterion) {
    let mut group = c.benchmark_group("decode_0pct_t1024");
    group.sample_size(40);
    group.measurement_time(Duration::from_secs(2));
    let t = 1024usize;
    for &k in &[100u32, 1000] {
        let source = noise(k as usize * t, 0x0000_D000 ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let scattered: Vec<(u32, Vec<u8>)> = (0..k)
            .map(|i| (i, source[i as usize * t..(i as usize + 1) * t].to_vec()))
            .collect();
        let ref_pkts: Vec<raptorq::EncodingPacket> = (0..k)
            .map(|i| {
                raptorq::EncodingPacket::new(
                    raptorq::PayloadId::new(0, i),
                    source[i as usize * t..(i as usize + 1) * t].to_vec(),
                )
            })
            .collect();

        let mut our_check = SourceBlockDecoder::new(k, t).unwrap();
        for (id, data) in &scattered {
            our_check.push(esi(*id), data).unwrap();
        }
        assert_eq!(our_check.source_block(), Some(source.as_slice()));
        let mut ref_check = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
        assert_eq!(
            ref_check.decode(ref_pkts.clone()).expect("complete"),
            source
        );

        group.throughput(Throughput::Bytes((k as usize * t) as u64));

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

        group.bench_with_input(
            BenchmarkId::new("raptor_q_scattered", k),
            &scattered,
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

        group.bench_with_input(
            BenchmarkId::new("cberner_owned", k),
            &ref_pkts,
            |b, pkts| {
                b.iter_batched(
                    || pkts.clone(),
                    |packets| {
                        let mut dec =
                            raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                        black_box(dec.decode(packets).expect("complete"));
                    },
                    BatchSize::PerIteration,
                );
            },
        );

        group.bench_with_input(
            BenchmarkId::new("cberner_cloned", k),
            &ref_pkts,
            |b, pkts| {
                b.iter(|| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(pkts.iter().cloned()).expect("complete"));
                });
            },
        );
    }
    group.finish();
}

fn bench_decode_5pct(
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
            group.measurement_time(Duration::from_secs(10));
        } else {
            group.sample_size(40);
            group.measurement_time(Duration::from_secs(2));
        }
        let source = noise(k as usize * t, data_seed ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let (our_pkts, ref_pkts) = build_loss_packets(k, t, &source, loss_seed ^ u64::from(k));
        group.throughput(Throughput::Bytes((k as usize * t) as u64));

        group.bench_with_input(BenchmarkId::new("raptor_q", k), &our_pkts, |b, pkts| {
            b.iter(|| {
                let mut dec = SourceBlockDecoder::new(k, t).unwrap();
                for (id, data) in pkts {
                    dec.push(esi(*id), data).unwrap();
                    if dec.is_complete() {
                        break;
                    }
                }
                black_box(dec.source_block().expect("complete"));
            });
        });

        group.bench_with_input(
            BenchmarkId::new("cberner_owned", k),
            &ref_pkts,
            |b, pkts| {
                b.iter_batched(
                    || pkts.clone(),
                    |packets| {
                        let mut dec =
                            raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                        black_box(dec.decode(packets).expect("complete"));
                    },
                    BatchSize::PerIteration,
                );
            },
        );

        group.bench_with_input(
            BenchmarkId::new("cberner_cloned", k),
            &ref_pkts,
            |b, pkts| {
                b.iter(|| {
                    let mut dec =
                        raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                    black_box(dec.decode(pkts.iter().cloned()).expect("complete"));
                });
            },
        );
    }
    group.finish();
}

fn decode_5pct_t64(c: &mut Criterion) {
    bench_decode_5pct(
        c,
        "decode_5pct_t64",
        64,
        &[10, 100, 1000, 56_403],
        0x5EED,
        0x5105_0000,
    );
}

fn decode_5pct_t1024(c: &mut Criterion) {
    bench_decode_5pct(
        c,
        "decode_5pct_t1024",
        1024,
        &[100, 1000],
        0x5EED_1024,
        0x5105_1024,
    );
}

fn object_multiblock(c: &mut Criterion) {
    let mut group = c.benchmark_group("object_8x100_t1024");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(2));
    let z = 8u8;
    let k = 100u32;
    let t = 1024usize;
    let f = u64::from(z) * u64::from(k) * t as u64;
    let object = noise(f as usize, 0x0B1E_C708);
    let our_oti = Oti::new(f, t as u16, z, 1, 1).unwrap();
    let geo = Geometry::new(our_oti).unwrap();
    let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t as u16, z, 1, 1);

    // Verify object repairs match byte for byte.
    let mut expected_repairs = vec![0u8; usize::from(z) * t];
    {
        let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
        for (sbn, dst) in expected_repairs.chunks_exact_mut(t).enumerate() {
            enc.encode_into(SourceBlockNumber::new(sbn as u8), esi(k), dst)
                .unwrap();
        }
    }
    let cb_enc = raptorq::Encoder::new(&object, ref_oti);
    for (sbn, block) in cb_enc.get_block_encoders().iter().enumerate() {
        assert_eq!(
            block.repair_packets(0, 1)[0].data(),
            &expected_repairs[sbn * t..(sbn + 1) * t]
        );
    }

    group.throughput(Throughput::Bytes(f));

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

    // Multi-block decode at 5% loss per block.
    let mut all_our = Vec::new();
    let mut all_ref = Vec::new();
    for sbn in 0..z {
        let off = sbn as usize * k as usize * t;
        let blk = &object[off..off + k as usize * t];
        let (our_p, ref_p) = build_loss_packets(k, t, blk, 0x8000 + u64::from(sbn));
        for (id, data) in our_p {
            all_our.push((SourceBlockNumber::new(sbn), esi(id), data));
        }
        for rp in ref_p {
            all_ref.push(raptorq::EncodingPacket::new(
                raptorq::PayloadId::new(sbn, rp.payload_id().encoding_symbol_id()),
                rp.data().to_vec(),
            ));
        }
    }

    // Verify both object decoders recover exact object bytes.
    {
        let mut recovered = vec![0u8; f as usize];
        let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
        for (sbn, id, data) in &all_our {
            let _ = dec.push(*sbn, *id, data).unwrap();
        }
        dec.write_object_into(&mut recovered).unwrap();
        assert_eq!(recovered, object);
    }
    {
        let mut dec = raptorq::Decoder::new(ref_oti);
        let recovered = all_ref
            .clone()
            .into_iter()
            .find_map(|p| dec.decode(p))
            .expect("cberner object decode failed");
        assert_eq!(recovered, object);
    }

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
        &all_ref,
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
        &all_ref,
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

    group.finish();
}

criterion_group!(
    benches,
    plan_build,
    prepare_t64,
    prepare_t1024,
    repair,
    decode_0pct,
    decode_5pct_t64,
    decode_5pct_t1024,
    object_multiblock,
);
criterion_main!(benches);
