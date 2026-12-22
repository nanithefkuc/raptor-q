//! Per-operation heap allocation count and allocated-byte profiler for Rust
//! (`raptor-q`, `cberner/raptorq`) and Go (`graptor-q`, `xssnick/raptorq`)
//! RFC 6330 codecs.
//!
//! Rust allocations are counted via a thread-local `#[global_allocator]`
//! wrapping `std::alloc::System` (measuring `alloc` + `alloc_zeroed` +
//! `realloc`). Go runtime allocations are sampled via `runtime.ReadMemStats`
//! (`Mallocs` and `TotalAlloc` deltas averaged over synchronous single-threaded
//! runs).

#![deny(unsafe_code)]

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::num::NonZeroU64;
use std::alloc::System;
use std::hint::black_box;

use raptor_q::{
    EncodingPlan, EncodingSymbolId, Geometry, ObjectDecoder, ObjectEncoder, Oti,
    SourceBlockDecoder, SourceBlockEncoder, SourceBlockNumber,
};
use raptor_q_native_bench::{
    GraptorqEncoder, XssnickEncoder, go_memstats, graptorq_decode, graptorq_object_decode,
    graptorq_object_encode, graptorq_prepare, xssnick_decode, xssnick_prepare,
};
use wchannel::rng::{Domain, Seed};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_CALLS: Cell<u64> = const { Cell::new(0) };
    static ALLOC_BYTES: Cell<u64> = const { Cell::new(0) };
}

struct CountingAllocator;

#[allow(unsafe_code)]
#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator;

fn record_alloc(size: usize) {
    let _ = COUNTING.try_with(|flag| {
        if flag.get() {
            let _ = ALLOC_CALLS.try_with(|c| c.set(c.get().wrapping_add(1)));
            let _ = ALLOC_BYTES.try_with(|b| b.set(b.get().wrapping_add(size as u64)));
        }
    });
}

// SAFETY:
// ALLOCATOR DELEGATION
// SINCE: every method forwards unchanged pointers and layouts to
//        `std::alloc::System`, and thread-local counter updates use a
//        const-initialized `Cell` via fallible `try_with` and wrapping
//        arithmetic so they never allocate, recurse, or unwind.
// THUS: `CountingAllocator` satisfies every `GlobalAlloc` safety invariant.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        // SAFETY:
        // FORWARDING
        // SINCE: `layout` satisfies the caller-guaranteed `GlobalAlloc::alloc` precondition.
        // THUS: delegating to `System::alloc` is sound.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        // SAFETY:
        // FORWARDING
        // SINCE: `layout` satisfies the caller-guaranteed `GlobalAlloc::alloc_zeroed` precondition.
        // THUS: delegating to `System::alloc_zeroed` is sound.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY:
        // FORWARDING
        // SINCE: `ptr` and `layout` satisfy the caller-guaranteed `GlobalAlloc::dealloc` precondition.
        // THUS: delegating to `System::dealloc` is sound.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc(new_size);
        // SAFETY:
        // FORWARDING
        // SINCE: `ptr`, `layout`, and `new_size` satisfy `GlobalAlloc::realloc` preconditions.
        // THUS: delegating to `System::realloc` is sound.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn measure_rust<R, F: FnMut() -> R>(mut f: F) -> (u64, u64) {
    // Warm up once so one-time LazyLock / dispatch initializations are excluded.
    black_box(f());
    ALLOC_CALLS.with(|c| c.set(0));
    ALLOC_BYTES.with(|b| b.set(0));
    COUNTING.with(|flag| flag.set(true));
    let res = f();
    black_box(res);
    COUNTING.with(|flag| flag.set(false));
    (ALLOC_CALLS.with(Cell::get), ALLOC_BYTES.with(Cell::get))
}

fn measure_rust_with_setup<I, R, S: FnMut() -> I, F: FnMut(I) -> R>(
    mut setup: S,
    mut f: F,
) -> (u64, u64) {
    let warm = setup();
    black_box(f(warm));
    let input = black_box(setup());
    ALLOC_CALLS.with(|c| c.set(0));
    ALLOC_BYTES.with(|b| b.set(0));
    COUNTING.with(|flag| flag.set(true));
    let res = f(input);
    black_box(res);
    COUNTING.with(|flag| flag.set(false));
    (ALLOC_CALLS.with(Cell::get), ALLOC_BYTES.with(Cell::get))
}

fn measure_go<F: FnMut()>(iters: u64, mut f: F) -> (u64, u64) {
    f();
    let (m0, b0) = go_memstats();
    for _ in 0..iters {
        f();
    }
    let (m1, b1) = go_memstats();
    (m1.saturating_sub(m0) / iters, b1.saturating_sub(b0) / iters)
}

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

fn build_loss_bundle(k: u32, t: usize, source: &[u8], seed: u64) -> LossBundle {
    let kept = kept_source_esis(k, seed);
    let lost = k as usize - kept.len();
    let oti =
        raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
    let mut our_enc = SourceBlockEncoder::new(k, t, source).unwrap();
    let ref_enc = raptorq::SourceBlockEncoder::new(0, &oti, source);

    let mut our_pkts = Vec::with_capacity(k as usize + 4);
    let mut cberner_pkts = Vec::with_capacity(k as usize + 4);
    let mut flat_esis = Vec::with_capacity(k as usize + 4);
    let mut flat_syms = Vec::with_capacity((k as usize + 4) * t);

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
        assert_eq!(sym.as_slice(), rpkt.data());
        our_pkts.push((repair_esi, sym.clone()));
        flat_esis.push(repair_esi);
        flat_syms.extend_from_slice(&sym);
        cberner_pkts.push(rpkt);
    }

    LossBundle {
        our_pkts,
        cberner_pkts,
        flat_esis,
        flat_syms,
    }
}

fn pair_json(allocs: u64, bytes: u64) -> String {
    format!("{{\"allocs\":{allocs},\"bytes\":{bytes}}}")
}

fn main() {
    let mut rows: Vec<String> = Vec::new();
    let mut push_row = |key: &str, entries: Vec<(&str, (u64, u64))>| {
        let body: Vec<String> = entries
            .into_iter()
            .map(|(k, (a, b))| format!("\"{k}\":{}", pair_json(a, b)))
            .collect();
        rows.push(format!("\"{key}\":{{{}}}", body.join(",")));
    };

    // 1. Standalone encoding-plan construction.
    for &k in &[100u32, 1000, 56_403] {
        let rq = measure_rust(|| EncodingPlan::new(k).unwrap());
        let cb = measure_rust(|| raptorq::SourceBlockEncodingPlan::generate(k as u16));
        push_row(
            &format!("plan_build/{k}"),
            vec![("raptor_q", rq), ("cberner", cb)],
        );
    }

    // 2. Single-block prepare (cold & explicit plan / cached).
    for &(k, t, go_iters) in &[(100u32, 64usize, 8u64), (1000, 1024, 8), (56_403, 64, 2)] {
        let source = noise(k as usize * t, 0xBEEF ^ u64::from(k) ^ t as u64);
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let our_plan = EncodingPlan::new(k).unwrap();
        let cb_plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);

        let mut out = vec![0u8; t];
        let rq_cold = measure_rust(|| {
            let mut enc = SourceBlockEncoder::new(k, t, &source).unwrap();
            enc.encode_into(esi(k), &mut out).unwrap();
        });
        let rq_plan = measure_rust(|| {
            let mut enc = SourceBlockEncoder::with_plan(&our_plan, t, &source).unwrap();
            enc.encode_into(esi(k), &mut out).unwrap();
        });
        let cb_cold = measure_rust(|| {
            let plan = raptorq::SourceBlockEncodingPlan::generate(k as u16);
            let enc = raptorq::SourceBlockEncoder::with_encoding_plan(0, &oti, &source, &plan);
            enc.repair_packets(0, 1)
        });
        let cb_exp = measure_rust(|| {
            let enc = raptorq::SourceBlockEncoder::with_encoding_plan(0, &oti, &source, &cb_plan);
            enc.repair_packets(0, 1)
        });
        let cb_cached = measure_rust(|| {
            let enc = raptorq::SourceBlockEncoder::new(0, &oti, &source);
            enc.repair_packets(0, 1)
        });
        let gq_cold = measure_go(go_iters, || {
            graptorq_prepare(k, t, &source, &mut out, false)
        });
        let gq_cached = measure_go(go_iters, || graptorq_prepare(k, t, &source, &mut out, true));

        let mut cold_entries = vec![
            ("raptor_q", rq_cold),
            ("cberner_cold", cb_cold),
            ("graptor_q_cold", gq_cold),
        ];
        if k <= 1000 {
            let xs = measure_go(go_iters, || xssnick_prepare(k, t, &source, &mut out));
            cold_entries.push(("xssnick", xs));
        }
        push_row(&format!("prepare_cold/k{k}_t{t}"), cold_entries);

        push_row(
            &format!("prepare_plan/k{k}_t{t}"),
            vec![
                ("raptor_q_explicit_plan", rq_plan),
                ("cberner_explicit_plan", cb_exp),
                ("cberner_cached", cb_cached),
                ("graptor_q_cached", gq_cached),
            ],
        );
    }

    // 3. Steady-state repair generation (K=1000, batch=64, T=64 & T=1024).
    for &t in &[64usize, 1024] {
        let k = 1000u32;
        let batch = 64u32;
        let source = noise(k as usize * t, 0xF00D ^ t as u64);
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let mut our_enc = SourceBlockEncoder::new(k, t, &source).unwrap();
        let mut sym = vec![0u8; t];
        our_enc.encode_into(esi(k), &mut sym).unwrap();
        let cb_enc = raptorq::SourceBlockEncoder::new(0, &oti, &source);
        let gq_enc = GraptorqEncoder::new(k, t, &source);
        let xs_enc = XssnickEncoder::new(k, t, &source);

        let mut single = vec![0u8; t];
        let rq_stream = measure_rust(|| {
            for i in 0..batch {
                our_enc.encode_into(esi(k + 1 + i), &mut single).unwrap();
            }
        });
        let mut full = vec![0u8; batch as usize * t];
        let rq_buf = measure_rust(|| {
            for (i, dst) in full.chunks_exact_mut(t).enumerate() {
                our_enc.encode_into(esi(k + 1 + i as u32), dst).unwrap();
            }
        });
        let rq_owned = measure_rust(|| {
            let mut pkts = Vec::with_capacity(batch as usize);
            for i in 0..batch {
                let id = esi(k + 1 + i);
                let mut buf = vec![0u8; t];
                our_enc.encode_into(id, &mut buf).unwrap();
                pkts.push((id, buf));
            }
            pkts
        });
        let cb_rep = measure_rust(|| cb_enc.repair_packets(1, batch));
        let gq_rep = measure_go(16, || gq_enc.repairs(k + 1, batch, &mut full));
        let xs_rep = measure_go(16, || xs_enc.repairs(k + 1, batch, &mut full));

        push_row(
            &format!("repair_batch64/{t}"),
            vec![
                ("raptor_q_streaming", rq_stream),
                ("raptor_q_buffered", rq_buf),
                ("raptor_q_owned", rq_owned),
                ("cberner", cb_rep),
                ("graptor_q", gq_rep),
                ("xssnick", xs_rep),
            ],
        );
    }

    // 4. Lossless decode (0% loss, T=1024, K=100 & K=1000).
    for &k in &[100u32, 1000] {
        let t = 1024usize;
        let source = noise(k as usize * t, 0x0000_D000 ^ u64::from(k));
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let scattered: Vec<(u32, Vec<u8>)> = (0..k)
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
        let mut go_out = vec![0u8; k as usize * t];

        let rq = measure_rust(|| {
            let mut dec = SourceBlockDecoder::new(k, t).unwrap();
            for i in 0..k {
                dec.push(esi(i), &source[i as usize * t..(i as usize + 1) * t])
                    .unwrap();
            }
            dec.source_block().expect("complete").len()
        });
        let rq_scat = measure_rust(|| {
            let mut dec = SourceBlockDecoder::new(k, t).unwrap();
            for (id, data) in &scattered {
                dec.push(esi(*id), data).unwrap();
            }
            dec.source_block().expect("complete").len()
        });
        let cb_owned = measure_rust_with_setup(
            || cb_pkts.clone(),
            |packets| {
                let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                dec.decode(packets).expect("complete")
            },
        );
        let cb_cloned = measure_rust(|| {
            let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
            dec.decode(cb_pkts.iter().cloned()).expect("complete")
        });
        let gq = measure_go(8, || {
            graptorq_decode(k, t, &flat_esis, &source, &mut go_out)
        });
        let xs = measure_go(8, || xssnick_decode(k, t, &flat_esis, &source, &mut go_out));

        push_row(
            &format!("decode_0pct/k{k}_t1024"),
            vec![
                ("raptor_q", rq),
                ("raptor_q_scattered", rq_scat),
                ("cberner_owned", cb_owned),
                ("cberner_cloned", cb_cloned),
                ("graptor_q", gq),
                ("xssnick", xs),
            ],
        );
    }

    // 5. Uniform 5% lossy decode.
    for &(k, t, go_iters) in &[(100u32, 64usize, 8u64), (1000, 1024, 8), (56_403, 64, 2)] {
        let source = noise(k as usize * t, 0x5EED ^ u64::from(k) ^ t as u64);
        let oti =
            raptorq::ObjectTransmissionInformation::new((k as usize * t) as u64, t as u16, 1, 1, 1);
        let bnd = build_loss_bundle(k, t, &source, 0x5105_0000 ^ u64::from(k));
        let mut go_out = vec![0u8; k as usize * t];

        let rq = measure_rust(|| {
            let mut dec = SourceBlockDecoder::new(k, t).unwrap();
            for (id, data) in &bnd.our_pkts {
                dec.push(esi(*id), data).unwrap();
                if dec.is_complete() {
                    break;
                }
            }
            dec.source_block().expect("complete").len()
        });
        let cb_owned = measure_rust_with_setup(
            || bnd.cberner_pkts.clone(),
            |packets| {
                let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
                dec.decode(packets).expect("complete")
            },
        );
        let cb_cloned = measure_rust(|| {
            let mut dec = raptorq::SourceBlockDecoder::new(0, &oti, (k as usize * t) as u64);
            dec.decode(bnd.cberner_pkts.iter().cloned())
                .expect("complete")
        });
        let gq = measure_go(go_iters, || {
            graptorq_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut go_out);
        });

        let mut entries = vec![
            ("raptor_q", rq),
            ("cberner_owned", cb_owned),
            ("cberner_cloned", cb_cloned),
            ("graptor_q", gq),
        ];
        if k <= 1000 {
            let xs = measure_go(go_iters, || {
                xssnick_decode(k, t, &bnd.flat_esis, &bnd.flat_syms, &mut go_out);
            });
            entries.push(("xssnick", xs));
        }
        push_row(&format!("decode_5pct/k{k}_t{t}"), entries);
    }

    // 6. Multi-block object encode & 5%-loss decode (8 x 100 x 1024 B).
    {
        let z = 8u8;
        let k = 100u32;
        let t = 1024usize;
        let f = u64::from(z) * u64::from(k) * t as u64;
        let object = noise(f as usize, 0x0B1E_C708);
        let our_oti = Oti::new(f, t as u16, z, 1, 1).unwrap();
        let geo = Geometry::new(our_oti).unwrap();
        let ref_oti = raptorq::ObjectTransmissionInformation::new(f, t as u16, z, 1, 1);

        let mut out_repairs = vec![0u8; usize::from(z) * t];
        let rq_enc = measure_rust(|| {
            let mut enc = ObjectEncoder::new(geo.clone(), &object).unwrap();
            for (sbn, dst) in out_repairs.chunks_exact_mut(t).enumerate() {
                enc.encode_into(SourceBlockNumber::new(sbn as u8), esi(k), dst)
                    .unwrap();
            }
        });
        let cb_enc = measure_rust(|| {
            let enc = raptorq::Encoder::new(&object, ref_oti);
            let mut reps = Vec::with_capacity(usize::from(z));
            for block in enc.get_block_encoders() {
                reps.push(block.repair_packets(0, 1));
            }
            reps
        });
        let gq_enc = measure_go(8, || {
            graptorq_object_encode(z, k, t, &object, &mut out_repairs);
        });
        push_row(
            "object_8x100_t1024/encode",
            vec![
                ("raptor_q", rq_enc),
                ("cberner", cb_enc),
                ("graptor_q", gq_enc),
            ],
        );

        let mut all_our = Vec::new();
        let mut all_cb = Vec::new();
        let mut all_sbns = Vec::new();
        let mut all_esis = Vec::new();
        let mut all_syms = Vec::new();
        for sbn in 0..z {
            let off = usize::from(sbn) * k as usize * t;
            let blk = &object[off..off + k as usize * t];
            let bnd = build_loss_bundle(k, t, blk, 0x8000 + u64::from(sbn));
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

        let mut recovered = vec![0u8; f as usize];
        let rq_dec = measure_rust(|| {
            let mut dec = ObjectDecoder::new(geo.clone()).unwrap();
            for (sbn, id, data) in &all_our {
                let _ = dec.push(*sbn, *id, data).unwrap();
            }
            dec.write_object_into(&mut recovered).unwrap();
        });
        let cb_dec_owned = measure_rust_with_setup(
            || all_cb.clone(),
            |packets| {
                let mut dec = raptorq::Decoder::new(ref_oti);
                packets
                    .into_iter()
                    .find_map(|p| dec.decode(p))
                    .expect("cberner object decode failed")
            },
        );
        let cb_dec_cloned = measure_rust(|| {
            let mut dec = raptorq::Decoder::new(ref_oti);
            all_cb
                .iter()
                .find_map(|p| dec.decode(p.clone()))
                .expect("cberner object decode failed")
        });
        let gq_dec = measure_go(8, || {
            graptorq_object_decode(z, k, t, &all_sbns, &all_esis, &all_syms, &mut recovered);
        });
        push_row(
            "object_8x100_t1024/decode_5pct",
            vec![
                ("raptor_q", rq_dec),
                ("cberner_owned", cb_dec_owned),
                ("cberner_cloned", cb_dec_cloned),
                ("graptor_q", gq_dec),
            ],
        );
    }

    println!("{{{}}}", rows.join(","));
}
