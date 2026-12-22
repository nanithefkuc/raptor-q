# AGENTS.md — `raptor-q`

Crate-local authority for `raptor-q` (Layer 4: RFC 6330 RaptorQ fountain codec
for object delivery). Shared ecosystem rules live in `../AGENTS.md`,
`../RULES.md`, and `../CONTRIBUTING.md`.

- **Unsafe residue ledger:** `UNSAFE.md`
- **Tooling scripts & constants:** `scripts/common.sh` (`scripts/{api,bench,checks,coverage,release-preflight}.sh`)

## Scope & Ownership

`raptor-q` owns RFC 6330 parameter tables, deterministic tuple and constraint
construction, object/source-block/sub-block partitioning, wire identifiers, and
the encoder/decoder state machines. GF(256) arithmetic and byte-buffer kernels
come from `fgf` (`FiniteField<2, 8, Polynomial<RS>>`, polynomial `0x11D`,
generator `2`); mixed sparse/dense elimination and inactivation come from
`gfm::hybrid::Hybrid`. No `unsafe` in `src/`, no private field loop, and no
second Gaussian elimination (`X2`, `X4`).

## Toolchain, Dependencies & Feature Matrix

- Package: `raptor-q` (`publish = false`, MIT; RFC table code components carry
  the IETF Trust Simplified BSD notice in `src/tables.rs`).
- MSRV: Rust `1.93`, edition `2024`, `#![cfg_attr(not(feature = "std"), no_std)]`
  + `alloc`, `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`,
  `#![warn(missing_debug_implementations)]`.
- Runtime dependencies (SemVer caret floors per `U4`, `default-features = false`,
  `features = ["alloc"]`):
  - `fgf = "4.5.0"`
  - `gfm = "2.3.0"`
- Dev-dependencies: `wchannel` (`tag = "v0.2.1"`, `U8`), `criterion = "0.8.2"`,
  `raptorq = "2.0.2"` (non-wasm cross-interop & competitor benchmarks).
- Features:
  - `default = ["std", "simd"]`
  - `std` — forwards `std` to `fgf`, `gfm`.
  - `simd` — implies `std`; forwards runtime-dispatched SIMD to `fgf`, `gfm`.
  - `simd512` — implies `simd`; forwards opt-in AVX-512 to `fgf`, `gfm`.
  - `internals` — visibility-only (`K5`), single facade `src/internals.rs`, no
    stability guarantee.

## Closed Public Module Surface (`A1`, `A2`)

Every stable item has one canonical path at the crate root; no backend facts or
`fgf`/`gfm` types appear in the stable API:

| Surface | Canonical Items |
| --- | --- |
| Wire & OTI | `FEC_ENCODING_ID`, `COMMON_OTI_LEN`, `SCHEME_SPECIFIC_OTI_LEN`, `OTI_LEN`, `MAX_TRANSFER_LENGTH`, `Oti`, `OtiError`, `derive_oti`, `PayloadId`, `PAYLOAD_ID_LEN`, `Packet`, `PacketSymbols` |
| Geometry & IDs | `Geometry`, `SourceBlockNumber`, `EncodingSymbolId`, `InternalSymbolId` |
| Block codec | `EncodingPlan`, `SourceBlockEncoder`, `SourceBlockDecoder`, `DecodeStatus` |
| Object codec | `ObjectEncoder`, `ObjectDecoder`, `ObjectEncodeError`, `ObjectDecodeError` |
| Errors | `WireError`, `ParameterError`, `EncodeError`, `DecodeError` (all `#[non_exhaustive]`, unconditional `core::error::Error`) |
| `raptor_q::internals` | Feature-gated (`internals = []`), unstable: `V0..V3`, `TABLE_2`, `DEGREE_THRESHOLDS`, `MAX_K_PRIME`, `Parameters`, `is_prime`, `smallest_prime_at_least`, `rand`, `Tuple`, `deg`, `tuple`, `enc_support`, `constraints::{ldpc, hdpc}` |

## Error Classification (`A3`)

| Condition | Mechanism |
| --- | --- |
| Field generator `alpha == 2` | `E1` (compile-time const assert) |
| Truncated/malformed wire input or §4.4.2 packet framing violation, non-zero reserved OTI octet, `F > MAX_TRANSFER_LENGTH`, invalid packet `T`/ESI | `E4` (`Result<_, WireError>` / `OtiError::Wire` / `ObjectDecodeError::Wire`) |
| Invalid `K`, zero `T`/`Z`/`N`/`Al`, `T % Al != 0`, `N > T/Al`, `F > 0 && Z > Kt`, `K > 56403`, overflow, invalid derivation | `E4` (`Result<_, ParameterError>` / `OtiError::Parameter`) |
| Wrong symbol buffer size, out-of-range SBN, empty object encode, internal invariant | `E4` (`Result<_, EncodeError>` / `ObjectEncodeError`) |
| Wrong symbol size, conflicting duplicate ESI, algebraically inconsistent system, incomplete object write | `E4` (`Result<_, DecodeError>` / `ObjectDecodeError`) |
| Rank deficiency (consistent, insufficient equations) | Status (`DecodeStatus::NeedMoreSymbols`), never an error |
| Direct slab/geometry/ESI precondition violation (`Geometry::{source_block_*,sub_block_offset,gather_symbol,scatter_symbol}`, `EncodingSymbolId::to_internal`) | `E3` (runtime panic with context) |

## Domain Invariants & Wire Determinism (`X7`)

- **Exact wire determinism:** Frozen tables (`tests/internals/tables.rs` FNV-64
  fingerprint), unsigned `mod 2^32` wrapping, `Tuple[K', X]` (using `K'` per
  interoperable implementations), ESI↔ISI translation, LDPC/HDPC row order,
  padding, and network byte order are frozen and guarded by differential
  fixtures (`tests/fixtures/`).
- **FEC is not integrity:** Docs never call recovered bytes "verified";
  conflicts and algebraic inconsistency are honest error bounds.
- **Zero-alloc steady state (`A4`):** Proven by `tests/zero_alloc.rs` under an
  isolated thread-local `GlobalAlloc`.
- **RFC naming:** Single-letter RFC variable names (`K`, `K'`, `L`, `P`, `W`,
  `d`, `a`, `b`, ...) are preserved intentionally.

## Tooling Quick Start (`U1`, `B1–B5`)

Run all commands on a remote compute node (`U1`); run `just --list` for the
exact surface:

```sh
just doctor
just test                     # --all-features (nextest when available)
just test tiers               # SIMD_BACKEND in {v4x, v3_gfni_crypto, v3, v2, scalar}
just validate                 # lint + deps + doc + default/doctests + miri + coverage (>=95%)
just validate <check>         # lint, doc, doc-stable, deps, features, miri, coverage, api, msrv, cross, package, publish-dry, release
just api-update               # rewrite committed api/ inventory (authorized API change only)
just bench <mode> [ARGS]      # run under etale-bench on a compute node (`just bench help`)
just release-preflight <X.Y.Z>
```

Never put timings or speedup claims in prose, doc comments, or commit messages
(`B5`); keep local planning notes and host aliases out of tracked files
(`U2–U3`).
