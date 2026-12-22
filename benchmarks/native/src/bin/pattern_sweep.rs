//! Multi-pattern uniform fixed-weight erasure decode distribution sweep.
//!
//! Generates independent deterministic erasure patterns using `wchannel` common
//! random numbers outside the timer, verifies byte-identical payload recovery
//! across all measured implementations on every pattern, and emits median
//! (p50), p95, worst-case (max) latency, and decoding success rate per
//! implementation as JSON on stdout.

#![forbid(unsafe_code)]

use core::num::NonZeroU64;
use std::hint::black_box;
use std::time::Instant;

use raptor_q::{
    EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti, SourceBlockDecoder,
    SourceBlockEncoder, SourceBlockNumber,
};
use raptor_q_native_bench::{graptorq_decode, graptorq_object_decode, xssnick_decode};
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
fn kept_source_esis_random(k: u32, lost: usize, seed: u64, stream: u64) -> Vec<u32> {
    let mut rng = Seed::new(seed).stream(stream).rng(Domain::PatternSupport);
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

struct PatternBundle {
    our_pkts: Vec<(u32, Vec<u8>)>,
    cberner_pkts: Vec<raptorq::EncodingPacket>,
    flat_esis: Vec<u32>,
    flat_syms: Vec<u8>,
}

struct Stats {
    succeeded: usize,
    total: usize,
    min_ns: f64,
    p50_ns: f64,
    p95_ns: f64,
    max_ns: f64,
}

fn median_f64(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn summarize(mut samples: Vec<f64>, succeeded: usize, total: usize) -> Stats {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    let p50 = if n % 2 == 1 {
        samples[n / 2]
    } else {
        0.5 * (samples[n / 2 - 1] + samples[n / 2])
    };
    let p95_idx = ((0.95 * n as f64).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    Stats {
        succeeded,
        total,
        min_ns: samples[0],
        p50_ns: p50,
        p95_ns: samples[p95_idx],
        max_ns: samples[n - 1],
    }
}

fn time_median<F: FnMut()>(repeats: usize, mut f: F) -> f64 {
    let mut vals = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        let t0 = Instant::now();
        f();
        vals.push(t0.elapsed().as_nanos() as f64);
    }
    median_f64(vals)
}

fn time_cberner_owned_median(
    repeats: usize,
    oti: &raptorq::ObjectTransmissionInformation,
    block_bytes: u64,
    pkts: &[raptorq::EncodingPacket],
) -> f64 {
    let mut vals = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        let cloned = black_box(pkts.to_vec());
        let t0 = Instant::now();
        let mut dec = raptorq::SourceBlockDecoder::new(0, oti, block_bytes);
        let out = dec.decode(cloned).expect("cberner decode");
        black_box(out);
        vals.push(t0.elapsed().as_nanos() as f64);
    }
    median_f64(vals)
}

fn format_stats(s: &Stats) -> String {
    format!(
        "{{\"succeeded\":{},\"total\":{},\"min_ns\":{:.1},\"p50_ns\":{:.1},\"p95_ns\":{:.1},\"max_ns\":{:.1}}}",
        s.succeeded, s.total, s.min_ns, s.p50_ns, s.p95_ns, s.max_ns
    )
}

struct SweepSpec {
    name: &'static str,
    k: u32,
    t: usize,
    patterns: usize,
    exhaustive_single: bool,
    repeats: usize,
    include_xssnick: bool,
    seed: u64,
}

fn run_single_block_sweep(spec: SweepSpec) -> String {
    let SweepSpec {
        name,
        k,
        t,
        patterns,
        exhaustive_single,
        repeats,
        include_xssnick,
        seed,
    } = spec;
    let source = noise(k as usize * t, seed ^ 0x55AA_1234);
    let lost = (k / 20).max(1) as usize;
    let needed_repairs = (lost + 2) as u32;
    let oti =
        raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);

    // Precompute the shared repair symbols once and verify byte parity.
    let mut our_enc = SourceBlockEncoder::new(k, t, &source).unwrap();
    let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, &source);
    let ref_repairs = ref_enc.repair_packets(0, needed_repairs);
    let mut our_repairs = Vec::with_capacity(needed_repairs as usize);
    let mut sym = vec![0u8; t];
    for (idx, rpkt) in ref_repairs.iter().enumerate() {
        let repair_esi = k + idx as u32;
        our_enc.encode_into(esi(repair_esi), &mut sym).unwrap();
        assert_eq!(sym.as_slice(), rpkt.data());
        our_repairs.push((repair_esi, sym.clone()));
    }

    let mut rq_times = Vec::with_capacity(patterns);
    let mut cb_times = Vec::with_capacity(patterns);
    let mut gq_times = Vec::with_capacity(patterns);
    let mut xs_times = Vec::with_capacity(patterns);
    let mut rq_ok = 0usize;
    let mut cb_ok = 0usize;
    let mut gq_ok = 0usize;
    let mut xs_ok = 0usize;

    let mut go_out = vec![0u8; k as usize * t];

    for p in 0..patterns {
        let kept: Vec<u32> = if exhaustive_single {
            (0..k).filter(|&i| i as usize != p).collect()
        } else {
            kept_source_esis_random(k, lost, seed, p as u64)
        };
        let cap = kept.len() + our_repairs.len();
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
        for ((repair_esi, bytes), rpkt) in our_repairs.iter().zip(ref_repairs.iter()) {
            our_pkts.push((*repair_esi, bytes.clone()));
            cberner_pkts.push(rpkt.clone());
            flat_esis.push(*repair_esi);
            flat_syms.extend_from_slice(bytes);
        }
        let bundle = PatternBundle {
            our_pkts,
            cberner_pkts,
            flat_esis,
            flat_syms,
        };

        // Verify parity & success on every pattern.
        {
            let mut dec = SourceBlockDecoder::new(k, t).unwrap();
            for (id, data) in &bundle.our_pkts {
                dec.push(esi(*id), data).unwrap();
                if dec.is_complete() {
                    break;
                }
            }
            assert_eq!(dec.source_block(), Some(source.as_slice()));
            rq_ok += 1;
        }
        {
            let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
            let out = dec
                .decode(bundle.cberner_pkts.clone())
                .expect("cberner pattern decode");
            assert_eq!(out.as_slice(), source.as_slice());
            cb_ok += 1;
        }
        {
            go_out.fill(0);
            graptorq_decode(k, t, &bundle.flat_esis, &bundle.flat_syms, &mut go_out);
            assert_eq!(go_out.as_slice(), source.as_slice());
            gq_ok += 1;
        }
        if include_xssnick {
            go_out.fill(0);
            xssnick_decode(k, t, &bundle.flat_esis, &bundle.flat_syms, &mut go_out);
            assert_eq!(go_out.as_slice(), source.as_slice());
            xs_ok += 1;
        }

        // Timed measurements (warmed by verification pass above).
        rq_times.push(time_median(repeats, || {
            let mut dec = SourceBlockDecoder::new(k, t).unwrap();
            for (id, data) in &bundle.our_pkts {
                dec.push(esi(*id), data).unwrap();
                if dec.is_complete() {
                    break;
                }
            }
            black_box(dec.source_block().expect("complete"));
        }));

        cb_times.push(time_cberner_owned_median(
            repeats,
            &oti,
            (k as usize * t) as u64,
            &bundle.cberner_pkts,
        ));

        gq_times.push(time_median(repeats, || {
            graptorq_decode(k, t, &bundle.flat_esis, &bundle.flat_syms, &mut go_out);
            black_box(&go_out);
        }));

        if include_xssnick {
            xs_times.push(time_median(repeats, || {
                xssnick_decode(k, t, &bundle.flat_esis, &bundle.flat_syms, &mut go_out);
                black_box(&go_out);
            }));
        }
    }

    let mut entries = vec![
        format!(
            "\"raptor_q\":{}",
            format_stats(&summarize(rq_times, rq_ok, patterns))
        ),
        format!(
            "\"cberner_owned\":{}",
            format_stats(&summarize(cb_times, cb_ok, patterns))
        ),
        format!(
            "\"graptor_q\":{}",
            format_stats(&summarize(gq_times, gq_ok, patterns))
        ),
    ];
    if include_xssnick {
        entries.push(format!(
            "\"xssnick\":{}",
            format_stats(&summarize(xs_times, xs_ok, patterns))
        ));
    }

    format!(
        "\"{name}\":{{\"k\":{k},\"t\":{t},\"patterns\":{patterns},\"lost\":{lost},\"extra_repairs\":2,\"repeats\":{repeats},\"results\":{{{}}}}}",
        entries.join(",")
    )
}

fn run_object_sweep(patterns: usize, repeats: usize) -> String {
    let z = 8u8;
    let k = 100u32;
    let t = 1024usize;
    let lost = 5usize;
    let needed_repairs = (lost + 2) as u32;
    let f = u64::from(z) * u64::from(k) * t as u64;
    let object = noise(f as usize, 0x0B1E_C799);
    let our_oti = Oti::new(f, t as u16, z, 1, 1).unwrap();
    let geo = Geometry::new(our_oti).unwrap();
    let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t as u16, z, 1, 1);

    // Precompute per-block repairs once and verify parity.
    let mut our_enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
    let ref_enc = raptorq::Encoder::new(&object, ref_oti);
    let mut block_repairs: Vec<Vec<(u32, Vec<u8>, raptorq::EncodingPacket)>> =
        Vec::with_capacity(usize::from(z));
    let mut sym = vec![0u8; t];
    for (sbn, blk_enc) in ref_enc.get_block_encoders().iter().enumerate() {
        let cb_reps = blk_enc.repair_packets(0, needed_repairs);
        let mut reps = Vec::with_capacity(needed_repairs as usize);
        for (idx, rpkt) in cb_reps.into_iter().enumerate() {
            let repair_esi = k + idx as u32;
            our_enc
                .encode_into(SourceBlockNumber::new(sbn as u8), esi(repair_esi), &mut sym)
                .unwrap();
            assert_eq!(sym.as_slice(), rpkt.data());
            reps.push((repair_esi, sym.clone(), rpkt));
        }
        block_repairs.push(reps);
    }

    let mut rq_times = Vec::with_capacity(patterns);
    let mut cb_times = Vec::with_capacity(patterns);
    let mut gq_times = Vec::with_capacity(patterns);
    let mut rq_ok = 0usize;
    let mut cb_ok = 0usize;
    let mut gq_ok = 0usize;
    let mut recovered = vec![0u8; f as usize];

    for p in 0..patterns {
        let mut all_our = Vec::new();
        let mut all_cb = Vec::new();
        let mut all_sbns = Vec::new();
        let mut all_esis = Vec::new();
        let mut all_syms = Vec::new();

        for sbn in 0..z {
            let off = usize::from(sbn) * k as usize * t;
            let blk = &object[off..off + k as usize * t];
            let kept = kept_source_esis_random(
                k,
                lost,
                0x8000_0000 ^ u64::from(sbn),
                (p as u64) * 16 + u64::from(sbn),
            );
            for &i in &kept {
                let slice = &blk[i as usize * t..(i as usize + 1) * t];
                all_our.push((SourceBlockNumber::new(sbn), esi(i), slice.to_vec()));
                all_cb.push(raptorq::EncodingPacket::new(
                    raptorq::PayloadId::new(sbn, i),
                    slice.to_vec(),
                ));
                all_sbns.push(sbn);
                all_esis.push(i);
                all_syms.extend_from_slice(slice);
            }
            for (repair_esi, bytes, rpkt) in &block_repairs[usize::from(sbn)] {
                all_our.push((SourceBlockNumber::new(sbn), esi(*repair_esi), bytes.clone()));
                all_cb.push(rpkt.clone());
                all_sbns.push(sbn);
                all_esis.push(*repair_esi);
                all_syms.extend_from_slice(bytes);
            }
        }

        // Verify all three object decoders recover exact object bytes.
        {
            recovered.fill(0);
            let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
            for (sbn, id, data) in &all_our {
                let _ = dec.push(*sbn, *id, data).unwrap();
            }
            dec.write_object_into(&mut recovered).unwrap();
            assert_eq!(recovered, object);
            rq_ok += 1;
        }
        {
            let mut dec = raptorq::Decoder::new(ref_oti);
            let out = all_cb
                .clone()
                .into_iter()
                .find_map(|pkt| dec.decode(pkt))
                .expect("cberner object sweep decode");
            assert_eq!(out, object);
            cb_ok += 1;
        }
        {
            recovered.fill(0);
            graptorq_object_decode(z, k, t, &all_sbns, &all_esis, &all_syms, &mut recovered);
            assert_eq!(recovered, object);
            gq_ok += 1;
        }

        rq_times.push(time_median(repeats, || {
            let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
            for (sbn, id, data) in &all_our {
                let _ = dec.push(*sbn, *id, data).unwrap();
            }
            dec.write_object_into(&mut recovered).unwrap();
            black_box(&recovered);
        }));

        {
            let mut vals = Vec::with_capacity(repeats);
            for _ in 0..repeats {
                let cloned = black_box(all_cb.clone());
                let t0 = Instant::now();
                let mut dec = raptorq::Decoder::new(ref_oti);
                let out = cloned
                    .into_iter()
                    .find_map(|pkt| dec.decode(pkt))
                    .expect("cberner object decode failed");
                black_box(out);
                vals.push(t0.elapsed().as_nanos() as f64);
            }
            cb_times.push(median_f64(vals));
        }

        gq_times.push(time_median(repeats, || {
            graptorq_object_decode(z, k, t, &all_sbns, &all_esis, &all_syms, &mut recovered);
            black_box(&recovered);
        }));
    }

    format!(
        "\"object_8x100_t1024\":{{\"z\":{z},\"k\":{k},\"t\":{t},\"patterns\":{patterns},\"lost_per_block\":{lost},\"extra_repairs\":2,\"repeats\":{repeats},\"results\":{{\"raptor_q\":{},\"cberner_owned\":{},\"graptor_q\":{}}}}}",
        format_stats(&summarize(rq_times, rq_ok, patterns)),
        format_stats(&summarize(cb_times, cb_ok, patterns)),
        format_stats(&summarize(gq_times, gq_ok, patterns)),
    )
}

fn main() {
    let quick = std::env::args().any(|a| a == "--test");
    let entries = if quick {
        vec![
            run_single_block_sweep(SweepSpec {
                name: "k10_t64",
                k: 10,
                t: 64,
                patterns: 10,
                exhaustive_single: true,
                repeats: 1,
                include_xssnick: true,
                seed: 0xA010_0064,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k100_t64",
                k: 100,
                t: 64,
                patterns: 4,
                exhaustive_single: false,
                repeats: 1,
                include_xssnick: true,
                seed: 0xA100_0064,
            }),
            run_object_sweep(2, 1),
        ]
    } else {
        vec![
            run_single_block_sweep(SweepSpec {
                name: "k10_t64",
                k: 10,
                t: 64,
                patterns: 10,
                exhaustive_single: true,
                repeats: 15,
                include_xssnick: true,
                seed: 0xA010_0064,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k100_t64",
                k: 100,
                t: 64,
                patterns: 128,
                exhaustive_single: false,
                repeats: 7,
                include_xssnick: true,
                seed: 0xA100_0064,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k100_t1024",
                k: 100,
                t: 1024,
                patterns: 128,
                exhaustive_single: false,
                repeats: 7,
                include_xssnick: true,
                seed: 0xA100_1024,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k1000_t64",
                k: 1000,
                t: 64,
                patterns: 64,
                exhaustive_single: false,
                repeats: 5,
                include_xssnick: true,
                seed: 0x000A_1000_0064,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k1000_t1024",
                k: 1000,
                t: 1024,
                patterns: 64,
                exhaustive_single: false,
                repeats: 5,
                include_xssnick: true,
                seed: 0x000A_1000_1024,
            }),
            run_single_block_sweep(SweepSpec {
                name: "k56403_t64",
                k: 56_403,
                t: 64,
                patterns: 16,
                exhaustive_single: false,
                repeats: 3,
                include_xssnick: false,
                seed: 0x00A5_6403_0064,
            }),
            run_object_sweep(32, 5),
        ]
    };
    println!("{{{}}}", entries.join(","));
}
