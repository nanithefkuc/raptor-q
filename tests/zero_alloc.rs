//! Steady-state allocation proof: after warm-up, repair generation,
//! decoder ingest within reserved capacity, and re-solves allocate
//! nothing. Counted with a thread-local counting global allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use raptor_q::{
    DecodeError, DecodeStatus, EncodingPlan, EncodingSymbolId, Geometry, ObjectDecoder,
    ObjectEncoder, Oti, Packet, PayloadId, SourceBlockDecoder, SourceBlockEncoder,
    SourceBlockNumber,
};

/// A global allocator that counts calls to `alloc` on the current thread.
struct CountingAllocator;

thread_local! {
    // Per-thread tally: libtest runs each `#[test]` on its own worker thread,
    // so a process-global counter would also see the harness thread's
    // allocations. A const initializer keeps this off the lazy-init path so
    // touching it inside the allocator hook never re-enters `alloc`.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

// SAFETY:
// ALLOCATION CONTRACT
// SINCE: allocation and deallocation forward unchanged layouts and pointers to
//        `System`, and the default zeroed/reallocation methods use those hooks.
// THUS: returned storage and its release obey the `GlobalAlloc` contract.
// THREAD SAFETY
// SINCE: the counter is thread-local and `System` supports concurrent calls.
// THUS: allocator calls do not race on shared mutable state.
// UNWINDING
// SINCE: the const `Cell` has no destructor, `try_with` handles unavailable TLS,
//        and the counter uses wrapping arithmetic.
// THUS: bookkeeping cannot unwind from an allocator callback.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get().wrapping_add(1)));
        // SAFETY:
        // ALLOCATION CONTRACT
        // SINCE: the `GlobalAlloc::alloc` caller supplies a nonzero valid layout.
        // THUS: forwarding that layout satisfies `System.alloc`'s requirements.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY:
        // MEMORY VALIDITY
        // SINCE: the `GlobalAlloc::dealloc` caller supplies a live pointer returned
        //        by this allocator, whose storage comes exclusively from `System`.
        // THUS: `System.dealloc` receives a pointer it owns and may release.
        // ALIGNMENT
        // SINCE: the caller supplies the original allocation layout unchanged.
        // THUS: the size and alignment match the allocation being released.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn esi(value: u32) -> EncodingSymbolId {
    EncodingSymbolId::new(value).expect("24-bit ESI")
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

fn count_of(f: &mut dyn FnMut()) -> u64 {
    let before = ALLOCATIONS.with(Cell::get);
    f();
    ALLOCATIONS.with(Cell::get).wrapping_sub(before)
}

#[test]
fn steady_state_allocates_nothing() {
    // ---- Encoder: repeated repair generation after preparation. ----
    let (k, t) = (100u32, 16usize);
    let source = noise(k as usize * t, 0xA110_CA7E);
    let mut encoder = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut out = vec![0u8; t];
    encoder.encode_into(esi(k), &mut out).unwrap(); // warm: solve + first repair

    let repairs = count_of(&mut || {
        for esi_value in k..k + 64 {
            encoder.encode_into(esi(esi_value), &mut out).unwrap();
        }
    });
    assert_eq!(repairs, 0, "steady-state repair generation");

    let sources = count_of(&mut || {
        for esi_value in 0..k {
            encoder.encode_into(esi(esi_value), &mut out).unwrap();
        }
    });
    assert_eq!(sources, 0, "systematic symbol access");

    // ---- Planned encoder: zero allocations from first repair onward. ----
    let plan = EncodingPlan::new(k).unwrap();
    let mut planned = SourceBlockEncoder::with_plan(&plan, t, &source).unwrap();
    let planned_repairs = count_of(&mut || {
        for esi_value in k..k + 64 {
            planned.encode_into(esi(esi_value), &mut out).unwrap();
        }
    });
    assert_eq!(planned_repairs, 0, "planned steady-state repair generation");

    let planned_sources = count_of(&mut || {
        for esi_value in 0..k {
            planned.encode_into(esi(esi_value), &mut out).unwrap();
        }
    });
    assert_eq!(planned_sources, 0, "planned systematic symbol access");

    // ---- Decoder: ingest within reserved capacity, duplicate ingest,
    // re-solves, and recovery all allocate nothing after warm-up. ----
    let mut enc2 = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut decoder = SourceBlockDecoder::new(k, t).unwrap();

    // Push K-2 true repairs (below the auto-solve threshold mostly), warm
    // with one forced solve, then assert zero on everything after.
    for i in 0..k - 2 {
        enc2.encode_into(esi(k + i), &mut out).unwrap();
        decoder.push(esi(k + i), &out).unwrap();
    }
    let _ = decoder.try_decode().unwrap(); // warm: first solve grows buffers
    let warmed = count_of(&mut || {
        let _ = decoder.try_decode().unwrap();
        let _ = decoder.try_decode().unwrap();
    });
    assert_eq!(warmed, 0, "repeated re-solve");
    enc2.encode_into(esi(k), &mut out).unwrap();
    let dup = count_of(&mut || {
        decoder.push(esi(k), &out).unwrap(); // identical duplicate
    });
    assert_eq!(dup, 0, "duplicate ingest");
    // Post-completion verification: both new valid ESIs and corrupted ESIs
    // verify directly against solved intermediates with zero allocations.
    let mut enc3 = SourceBlockEncoder::new(k, t, &source).unwrap();
    let mut fast = SourceBlockDecoder::new(k, t).unwrap();
    let mut first = vec![0u8; t];
    enc3.encode_into(esi(k), &mut first).unwrap();
    fast.push(esi(k), &first).unwrap();
    for i in 1..k + 2 {
        enc3.encode_into(esi(k + i), &mut out).unwrap();
        fast.push(esi(k + i), &out).unwrap();
    }
    assert!(fast.is_complete());
    let mut extra_valid = vec![0u8; t];
    enc3.encode_into(esi(k + 500), &mut extra_valid).unwrap();
    let mut extra_bad = extra_valid.clone();
    extra_bad[0] ^= 0xFF;
    let post_complete = count_of(&mut || {
        assert_eq!(
            fast.push(esi(k + 500), &extra_valid),
            Ok(DecodeStatus::Complete)
        );
        assert_eq!(
            fast.push(esi(k + 501), &extra_bad),
            Err(DecodeError::InconsistentSymbols)
        );
    });
    assert_eq!(post_complete, 0, "post-completion symbol verification");

    fast.try_decode().unwrap(); // warm: first solve at this exact row count
    let replay = count_of(&mut || {
        fast.try_decode().unwrap();
    });
    assert_eq!(replay, 0, "re-solve + recovery replay");
    assert_eq!(fast.source_block(), Some(&source[..]));

    // ---- ObjectDecoder::push_packet with short final source symbol ----
    let obj = noise(37, 0x5011);
    let geo = Geometry::new(Oti::new(37, 16, 1, 1, 1).unwrap()).unwrap();
    let mut obj_enc = ObjectEncoder::new(geo.clone(), &obj).unwrap();
    let mut obj_dec = ObjectDecoder::new(geo.clone()).unwrap();
    let mut s0 = vec![0u8; 16];
    let mut s1 = vec![0u8; 16];
    let mut s2 = vec![0u8; 16];
    obj_enc
        .encode_into(SourceBlockNumber::new(0), esi(0), &mut s0)
        .unwrap();
    obj_enc
        .encode_into(SourceBlockNumber::new(0), esi(1), &mut s1)
        .unwrap();
    obj_enc
        .encode_into(SourceBlockNumber::new(0), esi(2), &mut s2)
        .unwrap();
    // Push full symbols 0 and 1 (warming pre-completion path), then short
    // 5-octet final symbol 2; pushing a pre-completion short packet into a
    // warmed decoder or re-pushing after completion must not allocate for
    // padding extension.
    let p0 = Packet::new(PayloadId::new(SourceBlockNumber::new(0), esi(0)), 16, &s0).unwrap();
    let p1 = Packet::new(PayloadId::new(SourceBlockNumber::new(0), esi(1)), 16, &s1).unwrap();
    let p2_short = Packet::new(
        PayloadId::new(SourceBlockNumber::new(0), esi(2)),
        16,
        &s2[..5],
    )
    .unwrap();
    obj_dec.push_packet(p0).unwrap();
    obj_dec.push_packet(p1).unwrap();
    obj_dec.push_packet(p2_short).unwrap();
    assert!(obj_dec.is_complete());
    let short_tail_verify = count_of(&mut || {
        assert_eq!(obj_dec.push_packet(p2_short), Ok(DecodeStatus::Complete));
    });
    assert_eq!(short_tail_verify, 0, "short-tail push_packet zero-alloc");
}
