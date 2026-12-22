//! Safe Rust wrappers over Go RFC 6330 competitor adapters (`mstephenholl/graptor-q`
//! and `xssnick/raptorq`) built as a static c-archive from `go/`.
//!
//! Every foreign call is confined to the safe wrappers in this file; the
//! benchmark binary itself contains no `unsafe`.

#![deny(unsafe_code)]

use std::ffi::c_int;

/// `mstephenholl/graptor-q` release pinned in `go/go.mod`.
pub const GRAPTORQ_VERSION: &str = env!("RQ_BENCH_GRAPTORQ_VERSION");

/// `xssnick/raptorq` release pinned in `go/go.mod`.
pub const XSSNICK_VERSION: &str = env!("RQ_BENCH_XSSNICK_VERSION");

// SAFETY:
// SIGNATURE
// SINCE: each declaration matches the cgo-generated C prototype of the
//        `//export` function of the same name in `go/main.go`
//        (`C.uint32_t` as `u32`, `C.uint8_t` as `u8`, `C.size_t` as `usize`,
//        `C.uintptr_t` as `usize`, `C.int` as `c_int`).
// THUS: every call below uses the static c-archive's exact C ABI.
#[allow(unsafe_code)]
unsafe extern "C" {
    fn rq_graptorq_prepare(k: u32, t: usize, src: *const u8, out: *mut u8, cached: c_int) -> c_int;
    fn rq_graptorq_enc_new(k: u32, t: usize, src: *const u8) -> usize;
    fn rq_graptorq_enc_repairs(handle: usize, first_esi: u32, count: u32, out: *mut u8) -> c_int;
    fn rq_graptorq_enc_free(handle: usize);
    fn rq_graptorq_decode(
        k: u32,
        t: usize,
        esis: *const u32,
        syms: *const u8,
        count: usize,
        out: *mut u8,
    ) -> c_int;
    fn rq_graptorq_object_encode(
        z: u8,
        k: u32,
        t: usize,
        obj: *const u8,
        out_repairs: *mut u8,
    ) -> c_int;
    fn rq_graptorq_object_decode(
        z: u8,
        k: u32,
        t: usize,
        sbns: *const u8,
        esis: *const u32,
        syms: *const u8,
        count: usize,
        out: *mut u8,
    ) -> c_int;

    fn rq_xssnick_prepare(k: u32, t: usize, src: *const u8, out: *mut u8) -> c_int;
    fn rq_xssnick_enc_new(k: u32, t: usize, src: *const u8) -> usize;
    fn rq_xssnick_enc_repairs(handle: usize, first_esi: u32, count: u32, out: *mut u8) -> c_int;
    fn rq_xssnick_enc_free(handle: usize);
    fn rq_xssnick_decode(
        k: u32,
        t: usize,
        esis: *const u32,
        syms: *const u8,
        count: usize,
        out: *mut u8,
    ) -> c_int;

    fn rq_go_memstats(out_mallocs: *mut u64, out_total_alloc: *mut u64);
}

/// Prepare a single `graptor-q` block encoder and emit repair symbol `ESI = k`.
#[allow(unsafe_code)]
pub fn graptorq_prepare(k: u32, t: usize, src: &[u8], out: &mut [u8], cached: bool) {
    assert_eq!(src.len(), k as usize * t);
    assert_eq!(out.len(), t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `src` has exact length `k * t` and `out` has exact length `t`,
    //        and both borrows are live and disjoint for the duration of the
    //        synchronous C call.
    // THUS: `rq_graptorq_prepare` reads only within `src` and writes only
    //       within `out`.
    let rc =
        unsafe { rq_graptorq_prepare(k, t, src.as_ptr(), out.as_mut_ptr(), c_int::from(cached)) };
    assert_eq!(rc, 0, "graptor-q prepare failed with rc={rc}");
}

/// Prepared `graptor-q` block encoder handle for steady-state repair benchmarks.
#[derive(Debug)]
pub struct GraptorqEncoder {
    handle: usize,
    t: usize,
}

impl GraptorqEncoder {
    /// Construct and prepare a `graptor-q` block encoder for `src`.
    #[allow(unsafe_code)]
    pub fn new(k: u32, t: usize, src: &[u8]) -> Self {
        assert_eq!(src.len(), k as usize * t);
        // SAFETY:
        // MEMORY VALIDITY
        // SINCE: `src` is a live slice of exact length `k * t` and the Go
        //        adapter copies `src` into a Go-owned slice before returning.
        // THUS: the returned cgo handle retains no reference to Rust memory.
        let handle = unsafe { rq_graptorq_enc_new(k, t, src.as_ptr()) };
        assert_ne!(handle, 0, "graptor-q encoder construction failed");
        Self { handle, t }
    }

    /// Generate `count` consecutive repair symbols starting at `first_esi`.
    #[allow(unsafe_code)]
    pub fn repairs(&self, first_esi: u32, count: u32, out: &mut [u8]) {
        assert_eq!(out.len(), count as usize * self.t);
        // SAFETY:
        // HANDLE AND BUFFER VALIDITY
        // SINCE: `self.handle` is a live cgo handle owned by `self` and `out`
        //        is an exclusively borrowed mutable buffer of `count * t` bytes.
        // THUS: `rq_graptorq_enc_repairs` writes strictly within `out`.
        let rc =
            unsafe { rq_graptorq_enc_repairs(self.handle, first_esi, count, out.as_mut_ptr()) };
        assert_eq!(rc, 0, "graptor-q repair generation failed with rc={rc}");
    }
}

impl Drop for GraptorqEncoder {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY:
        // HANDLE OWNERSHIP
        // SINCE: `self.handle` was created by `rq_graptorq_enc_new` and is
        //        uniquely owned by `self`.
        // THUS: freeing it once in `Drop` cannot double-free or use-after-free.
        unsafe { rq_graptorq_enc_free(self.handle) };
    }
}

/// Decode one source block with `graptor-q` from flat `(esis, syms)` buffers.
#[allow(unsafe_code)]
pub fn graptorq_decode(k: u32, t: usize, esis: &[u32], syms: &[u8], out: &mut [u8]) {
    assert_eq!(syms.len(), esis.len() * t);
    assert_eq!(out.len(), k as usize * t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `esis`, `syms`, and `out` are live slices with verified lengths
    //        matching `(count, count * t, k * t)` for the duration of the call.
    // THUS: `rq_graptorq_decode` only reads `esis`/`syms` and writes `out`.
    let rc = unsafe {
        rq_graptorq_decode(
            k,
            t,
            esis.as_ptr(),
            syms.as_ptr(),
            esis.len(),
            out.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0, "graptor-q decode failed with rc={rc}");
}

/// Encode a `z`-block equal-`k` object with `graptor-q` using a fresh per-object
/// plan cache and emit repair `ESI = k` for each block.
#[allow(unsafe_code)]
pub fn graptorq_object_encode(z: u8, k: u32, t: usize, obj: &[u8], out_repairs: &mut [u8]) {
    assert_eq!(obj.len(), usize::from(z) * k as usize * t);
    assert_eq!(out_repairs.len(), usize::from(z) * t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `obj` has length `z * k * t`, `out_repairs` has length `z * t`,
    //        and both slices are live and disjoint across the synchronous call.
    // THUS: `rq_graptorq_object_encode` reads within `obj` and writes within
    //       `out_repairs`.
    let rc = unsafe { rq_graptorq_object_encode(z, k, t, obj.as_ptr(), out_repairs.as_mut_ptr()) };
    assert_eq!(rc, 0, "graptor-q object encode failed with rc={rc}");
}

/// Decode a `z`-block equal-`k` object with `graptor-q`.
#[allow(unsafe_code)]
pub fn graptorq_object_decode(
    z: u8,
    k: u32,
    t: usize,
    sbns: &[u8],
    esis: &[u32],
    syms: &[u8],
    out: &mut [u8],
) {
    assert_eq!(sbns.len(), esis.len());
    assert_eq!(syms.len(), esis.len() * t);
    assert_eq!(out.len(), usize::from(z) * k as usize * t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `sbns`, `esis`, `syms`, and `out` are live slices whose lengths
    //        match `(count, count, count * t, z * k * t)` for the call.
    // THUS: `rq_graptorq_object_decode` accesses only those valid ranges.
    let rc = unsafe {
        rq_graptorq_object_decode(
            z,
            k,
            t,
            sbns.as_ptr(),
            esis.as_ptr(),
            syms.as_ptr(),
            esis.len(),
            out.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0, "graptor-q object decode failed with rc={rc}");
}

/// Prepare a single `xssnick/raptorq` encoder and emit repair symbol `ESI = k`.
#[allow(unsafe_code)]
pub fn xssnick_prepare(k: u32, t: usize, src: &[u8], out: &mut [u8]) {
    assert_eq!(src.len(), k as usize * t);
    assert_eq!(out.len(), t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `src` has exact length `k * t` and `out` has exact length `t`,
    //        live and disjoint across the synchronous C call.
    // THUS: `rq_xssnick_prepare` reads within `src` and writes within `out`.
    let rc = unsafe { rq_xssnick_prepare(k, t, src.as_ptr(), out.as_mut_ptr()) };
    assert_eq!(rc, 0, "xssnick/raptorq prepare failed with rc={rc}");
}

/// Prepared `xssnick/raptorq` block encoder handle for steady-state repairs.
#[derive(Debug)]
pub struct XssnickEncoder {
    handle: usize,
    t: usize,
}

impl XssnickEncoder {
    /// Construct and prepare an `xssnick/raptorq` block encoder for `src`.
    #[allow(unsafe_code)]
    pub fn new(k: u32, t: usize, src: &[u8]) -> Self {
        assert_eq!(src.len(), k as usize * t);
        // SAFETY:
        // MEMORY VALIDITY
        // SINCE: `src` is a live slice of exact length `k * t` copied into a
        //        Go-owned buffer before returning.
        // THUS: the returned handle holds no reference to Rust memory.
        let handle = unsafe { rq_xssnick_enc_new(k, t, src.as_ptr()) };
        assert_ne!(handle, 0, "xssnick/raptorq encoder construction failed");
        Self { handle, t }
    }

    /// Generate `count` consecutive repair symbols starting at `first_esi`.
    #[allow(unsafe_code)]
    pub fn repairs(&self, first_esi: u32, count: u32, out: &mut [u8]) {
        assert_eq!(out.len(), count as usize * self.t);
        // SAFETY:
        // HANDLE AND BUFFER VALIDITY
        // SINCE: `self.handle` is a live cgo handle owned by `self` and `out`
        //        is an exclusively borrowed mutable buffer of `count * t` bytes.
        // THUS: `rq_xssnick_enc_repairs` writes strictly within `out`.
        let rc = unsafe { rq_xssnick_enc_repairs(self.handle, first_esi, count, out.as_mut_ptr()) };
        assert_eq!(rc, 0, "xssnick/raptorq repairs failed with rc={rc}");
    }
}

impl Drop for XssnickEncoder {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY:
        // HANDLE OWNERSHIP
        // SINCE: `self.handle` was created by `rq_xssnick_enc_new` and is
        //        uniquely owned by `self`.
        // THUS: freeing it once in `Drop` cannot double-free or use-after-free.
        unsafe { rq_xssnick_enc_free(self.handle) };
    }
}

/// Decode one source block with `xssnick/raptorq` from flat `(esis, syms)` buffers.
#[allow(unsafe_code)]
pub fn xssnick_decode(k: u32, t: usize, esis: &[u32], syms: &[u8], out: &mut [u8]) {
    assert_eq!(syms.len(), esis.len() * t);
    assert_eq!(out.len(), k as usize * t);
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `esis`, `syms`, and `out` are live slices of exact verified
    //        lengths `(count, count * t, k * t)` across the synchronous call.
    // THUS: `rq_xssnick_decode` accesses only those valid ranges.
    let rc = unsafe {
        rq_xssnick_decode(
            k,
            t,
            esis.as_ptr(),
            syms.as_ptr(),
            esis.len(),
            out.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0, "xssnick/raptorq decode failed with rc={rc}");
}

/// Read Go runtime cumulative `(mallocs, total_alloc_bytes)` counters via
/// `runtime.ReadMemStats`.
#[allow(unsafe_code)]
pub fn go_memstats() -> (u64, u64) {
    let mut mallocs = 0u64;
    let mut total_alloc = 0u64;
    // SAFETY:
    // MEMORY VALIDITY
    // SINCE: `mallocs` and `total_alloc` are live, aligned, disjoint stack
    //        `u64` variables for the duration of the synchronous C call.
    // THUS: `rq_go_memstats` writes exactly one `u64` to each out-pointer.
    unsafe { rq_go_memstats(&mut mallocs, &mut total_alloc) };
    (mallocs, total_alloc)
}
