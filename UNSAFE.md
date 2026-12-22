# `raptor-q` Unsafe Residue Ledger

Library code in `src/` enforces `#![forbid(unsafe_code)]` (`src/lib.rs`); all
architecture-specific SIMD kernels live upstream in `fgf` (reached through
`fgf` and `gfm`). There is zero `unsafe` code in `src/` or `benches/`.

The sole surviving `unsafe` residue in the library package is the test-only
`GlobalAlloc` adapter used to prove steady-state zero-allocation guarantees
(`RULES.md` `A4`, `K1`). Every `unsafe` item carries a per-item
`#[allow(unsafe_code)]` and an adjacent `SINCE–THUS` safety proof.

| Where | Why unsafe remains |
| --- | --- |
| `tests/zero_alloc.rs`: `CountingAllocator` (`GlobalAlloc::alloc`, `GlobalAlloc::dealloc`) | Test-only allocation counter for zero-allocation integration tests; forwards unchanged pointers and layouts to `std::alloc::System`, using a const-initialized `thread_local!` `Cell`, fallible `try_with`, and wrapping arithmetic to avoid re-entrancy or unwinding. |

`MIRI` is empty: the library owns no `unsafe`, so `just validate miri` reports
and skips.

## Benchmark harness residue

The `benchmarks/native` competitor harness is a separate `publish = false`
development crate with its own workspace, outside the library package (`Cargo.toml`
`include`). Its `src/lib.rs` enforces `#![deny(unsafe_code)]` at the crate root
and confines every foreign call to safe wrappers; `benches/all_competitors.rs`
contains no `unsafe`. Each item below carries a per-item `#[allow(unsafe_code)]`
and an adjacent `SINCE–THUS` safety proof.

| Where | Why unsafe remains |
| --- | --- |
| `benchmarks/native/src/lib.rs`: `unsafe extern "C"` block | Declarations of the cgo-exported C ABI entry points in `benchmarks/native/go/main.go` wrapping `mstephenholl/graptor-q`, `xssnick/raptorq`, and Go runtime memory-stats sampling; each signature matches its exact cgo prototype. |
| `benchmarks/native/src/lib.rs`: `graptorq_{prepare,decode,object_encode,object_decode}`, `GraptorqEncoder::{new,repairs}`, `Drop for GraptorqEncoder`, `xssnick_{prepare,decode}`, `XssnickEncoder::{new,repairs}`, `Drop for XssnickEncoder`, `go_memstats` | Synchronous calls into the Go c-archive adapters over live slices or stack out-pointers whose lengths and alignment are verified before each call; Go-side encoder handles are owned uniquely and freed once in `Drop`. |
| `benchmarks/native/src/bin/alloc_profile.rs`: `CountingAllocator` (`GlobalAlloc::{alloc,alloc_zeroed,dealloc,realloc}`) | Standalone dev-only allocation profiler measuring per-operation allocation counts and allocated bytes; forwards unchanged pointers and layouts to `std::alloc::System`, using a const-initialized `thread_local!` `Cell`, fallible `try_with`, and wrapping arithmetic to avoid re-entrancy or unwinding. |

These bindings execute foreign Go code that Miri cannot interpret, so they have
no Miri target; the harness verifies byte-for-byte repair symbol and decoded
payload parity across every implementation before timing.
