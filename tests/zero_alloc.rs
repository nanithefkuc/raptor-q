//! Steady-state allocation proof: after warm-up, repair generation,
//! decoder ingest within reserved capacity, and re-solves allocate
//! nothing. Counted with a global allocator; every assertion lives in one
//! test function so parallel test threads cannot pollute the count.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use raptor_q::{EncodingSymbolId, SourceBlockDecoder, SourceBlockEncoder};

static LIVE: AtomicU64 = AtomicU64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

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
    let before = LIVE.load(Ordering::Relaxed);
    f();
    LIVE.load(Ordering::Relaxed) - before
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
    // Post-completion verification replay: a forced re-solve plus full
    // source regeneration on the fixed row set. (Ingest of *new* symbols
    // allocates by design — each additional equation is stored once,
    // capacity growth — so it is not claimed here.)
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
    fast.try_decode().unwrap(); // warm: first solve at this exact row count
    let replay = count_of(&mut || {
        fast.try_decode().unwrap();
    });
    assert_eq!(replay, 0, "re-solve + recovery replay");
    assert_eq!(fast.source_block(), Some(&source[..]));
}
