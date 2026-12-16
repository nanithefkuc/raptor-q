# Benchmarks

## How to Read These Results

- Host order in every paired cell: `i7-12700K / i5-1135G7` (`-` means not measured).
- Main tables report each host's native best tier: `v3_gfni_crypto` (default features) on the i7-12700K and `v4x` (`--features simd512`) on the i5-1135G7. The matched-tier table isolates `simd512` on the i5-1135G7 within one session.
- Direction: lower latency (`µs`, `ms`, `ns/symbol`) is better; higher throughput (`GiB/s`) is better. Units appear in column headers only.
- Cells report Criterion medians (`median.point_estimate`); 95% confidence intervals, sample spreads, and raw metadata live in [benchmarks/sessions.json](benchmarks/sessions.json).
- Geometry & byte accounting: single-block cases cover `K` source symbols of `T` bytes (`K × T` payload bytes); steady-state repair emits 64 consecutive repair symbols at `K = 1,000` (`64 × T` bytes); multi-block object cases encode/decode `Z = 8` blocks of `K = 100`, `T = 1,024 B` (`F = 819,200` bytes). `GiB/s` uses binary gigabytes (`1,073,741,824 B`).

## Hosts & Provenance

| Host | Microarchitecture | Native Tier | Build | OS | Rust | Revision |
| --- | --- | --- | --- | --- | --- | --- |
| Intel Core i7-12700K | Alder Lake (x86-64-v3 + GFNI) | `v3_gfni_crypto` | default features | Linux 7.2.6-1-cachyos x86_64 | `1.100.1` | `0d1e8bd` |
| Intel Core i5-1135G7 | Tiger Lake (AVX-512 + GFNI) | `v4x` | `--features simd512` | Linux 7.2.7-arch1-1 x86_64 | `1.100.1` | `0d1e8bd` |

| Setting | Value |
| --- | --- |
| Execution | One pinned isolated core (`ETALE_CORE=8` / `3`), exclusive target CPU lock, ASLR disabled (`setarch x86_64 -R`) |
| Profile | `[profile.bench]`: thin LTO, `codegen-units = 1` |
| Tier evidence | `tests/backend.rs` with `RAPTOR_Q_REQUIRE_TIER` passed for `v3_gfni_crypto` on both hosts and `v4x` (`--all-features`) on the i5-1135G7 |
| Aggregation | Criterion `median.point_estimate` per case (30 samples for `K <= 1,000`, 10 for `K = 56,403`, 40 for repair batches, 25 for objects); each host from one session |
| Core dependencies | `fgf` 4.5.0, `gfm` 2.2.4 (locked in `benchmarks/native/Cargo.lock`; crate caret floor `2.2.3`), `wchannel` 0.2.0, `criterion` 0.8.2 |
| Benchmarked codecs | `raptor-q` (Rust, MIT, `0d1e8bd`); `cberner/raptorq` (`raptorq 2.0.2`, Rust, Apache-2.0); `mstephenholl/graptor-q` (`v0.2.2`, Go `1.27.1`, MIT, static c-archive); `xssnick/raptorq` (`v1.6.0`, Go `1.27.1`, MIT, static c-archive) |

## Single-Block Encode: Prepare + First Repair (`K = 10..1,000`)

Construct a single-block encoder over `K × T` bytes and emit repair symbol `ESI = K`. `cberner/raptorq` and `graptor-q` provide both cold solves (no encoding-plan cache) and cached-plan calls; `raptor-q` does not maintain a process-global plan cache.

| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 10 | 15.8 / 29.0 | 11.9 / 21.2 | 2.00 / 3.80 | 8.48 / 15.7 | 2.23 / 4.54 | 5.97 / 11.9 |
| 64 | 100 | 81.0 / 148 | 104 / 185 | 13.8 / 24.4 | 31.1 / 57.7 | 8.02 / 15.8 | 29.2 / 56.0 |
| 64 | 1,000 | 992 / 1,813 | 1,165 / 1,973 | 136 / 228 | 398 / 666 | 69.6 / 132 | 411 / 757 |
| 1,024 | 10 | 21.3 / 38.2 | 20.1 / 25.5 | 10.2 / 7.51 | 12.7 / 22.9 | 6.39 / 11.5 | 16.0 / 30.5 |
| 1,024 | 100 | 117 / 204 | 158 / 215 | 68.6 / 54.1 | 54.4 / 99.2 | 30.3 / 55.5 | 67.7 / 135 |
| 1,024 | 1,000 | 1,584 / 2,685 | 1,669 / 2,689 | 642 / 966 | 637 / 1,119 | 305 / 545 | 789 / 1,605 |

## Steady-State Repair Generation (`K = 1,000`, 64-Symbol Batch)

Emit 64 consecutive repair symbols from an already-prepared encoder at `K = 1,000`. Reported as per-symbol latency (`batch_ns / 64`) and aggregate batch throughput.

| Symbol Size (`B`) | Metric | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |
| ---: | --- | ---: | ---: | ---: | ---: |
| 64 | Latency (`ns/symbol`) | 52.9 / 102 | 209 / 376 | 67.7 / 133 | 57.1 / 113 |
| 64 | Throughput (`GiB/s`) | 1.13 / 0.586 | 0.285 / 0.158 | 0.881 / 0.447 | 1.04 / 0.530 |
| 1,024 | Latency (`ns/symbol`) | 145 / 274 | 301 / 511 | 127 / 243 | 190 / 412 |
| 1,024 | Throughput (`GiB/s`) | 6.58 / 3.48 | 3.16 / 1.87 | 7.52 / 3.92 | 5.02 / 2.31 |

![Steady-state repair throughput](benchmarks/charts/repair_throughput.svg)

## Single-Block Lossless Decode (0% Loss, `T = 1,024 B`)

Ingest all `K` source symbols (`ESI = 0..K`) and recover the complete source block with zero packet loss.

| `K` | Metric | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |
| ---: | --- | ---: | ---: | ---: | ---: |
| 100 | Latency (`µs`) | 3.49 / 5.11 | 9.13 / 16.0 | 23.9 / 40.9 | 7.17 / 12.0 |
| 100 | Throughput (`GiB/s`) | 27.3 / 18.7 | 10.5 / 5.95 | 4.00 / 2.33 | 13.3 / 7.95 |
| 1,000 | Latency (`µs`) | 46.1 / 68.3 | 134 / 232 | 260 / 546 | 91.8 / 165 |
| 1,000 | Throughput (`GiB/s`) | 20.7 / 14.0 | 7.10 / 4.11 | 3.67 / 1.75 | 10.4 / 5.79 |

![Lossless decode throughput](benchmarks/charts/lossless_decode.svg)

## Single-Block Lossy Decode (5% Independent Erasure, `K = 10..1,000`)

Drop `max(1, floor(K / 20))` source symbols selected by `wchannel` deterministic CRN sampling, feed the surviving source symbols plus repair symbols (`lost + 2` available), and recover the full source block.

| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 10 | 16.2 / 29.6 | 11.2 / 19.7 | 5.82 / 11.0 | 6.14 / 12.1 |
| 64 | 100 | 82.5 / 152 | 97.3 / 173 | 26.1 / 50.5 | 30.5 / 58.8 |
| 64 | 1,000 | 1,003 / 1,818 | 1,101 / 1,859 | 306 / 580 | 407 / 750 |
| 1,024 | 100 | 116 / 199 | 143 / 229 | 72.9 / 130 | 70.2 / 134 |
| 1,024 | 1,000 | 1,650 / 2,836 | 1,828 / 2,714 | 1,022 / 1,829 | 837 / 1,594 |

![5% erasure decode latency](benchmarks/charts/decode_5pct.svg)

## Maximum RFC Block Size (`K = 56,403`, `T = 64 B`, 3.44 MiB)

`xssnick/raptorq` is omitted (`-`) at `K = 56,403`.

| Operation | `raptor-q` (`ms`) | `cberner/raptorq` cold (`ms`) | `cberner/raptorq` cached (`ms`) | `graptor-q` cold (`ms`) | `graptor-q` cached (`ms`) | `xssnick/raptorq` (`ms`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Prepare + first repair | 133 / 262 | 116 / 205 | 10.3 / 18.1 | 31.1 / 54.3 | 4.60 / 11.8 | - / - |
| Decode (5% erasure, 2,820 lost) | 127 / 254 | 114 / 201 | - / - | 39.5 / 68.5 | - / - | - / - |

## Multi-Block Object Codec (`Z = 8`, `K = 100`, `T = 1,024 B`, `F = 800 KiB`)

`raptor-q` reuses its analyzed `gfm::hybrid::Hybrid` factorization across blocks sharing `K'` inside `ObjectEncoder`. `cberner/raptorq` and `graptor-q` use their default object APIs (which include their process-global encoding-plan caches on encode). `xssnick/raptorq` exposes a single-block API only (`-`).

| Operation | `raptor-q` (`µs`) | `cberner/raptorq` (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |
| --- | ---: | ---: | ---: | ---: |
| Encode (8 blocks + 1 repair/block) | 512 / 899 | 628 / 777 | 275 / 492 | - / - |
| Decode (5% erasure per block) | 1,222 / 2,094 | 1,521 / 2,153 | 592 / 1,107 | - / - |

![Multi-block object codec latency](benchmarks/charts/object_codec.svg)

## Matched Tiers on the i5-1135G7: `simd512`

Same session, same host (`Intel Core i5-1135G7`, `ETALE_CORE=3`). `v3_gfni_crypto` is the default feature build; `v4x` enables `--features simd512`. The fastest competitor column takes the minimum median across all competitors measured in that same session (using cold single-block prepare for parity with `raptor-q`'s uncached prepare).

| Workload | Unit | `raptor-q`, `v3_gfni_crypto` | `raptor-q`, `v4x` | Fastest competitor |
| --- | --- | ---: | ---: | ---: |
| Prepare `K = 100, T = 64 B` | `µs` | 149 | 148 | 56.0 (`xssnick/raptorq`) |
| Prepare `K = 1,000, T = 64 B` | `µs` | 1,808 | 1,813 | 666 (`graptor-q` cold) |
| Prepare `K = 56,403, T = 64 B` | `ms` | 266 | 262 | 54.3 (`graptor-q` cold) |
| Prepare `K = 1,000, T = 1,024 B` | `µs` | 2,850 | 2,685 | 1,119 (`graptor-q` cold) |
| Repair `K = 1,000, T = 64 B` (64-sym batch) | `ns/symbol` | 101 | 102 | 113 (`xssnick/raptorq`) |
| Repair `K = 1,000, T = 1,024 B` (64-sym batch) | `ns/symbol` | 271 | 274 | 243 (`graptor-q`) |
| 0% decode `K = 1,000, T = 1,024 B` | `µs` | 73.7 | 68.3 | 165 (`xssnick/raptorq`) |
| 5% decode `K = 100, T = 64 B` | `µs` | 153 | 152 | 50.5 (`graptor-q`) |
| 5% decode `K = 1,000, T = 64 B` | `µs` | 1,810 | 1,818 | 580 (`graptor-q`) |
| 5% decode `K = 56,403, T = 64 B` | `ms` | 257 | 254 | 68.5 (`graptor-q`) |
| 5% decode `K = 1,000, T = 1,024 B` | `µs` | 3,006 | 2,836 | 1,594 (`xssnick/raptorq`) |
| Object encode `8 × 100 × 1,024 B` | `µs` | 925 | 899 | 492 (`graptor-q`) |
| Object 5% decode `8 × 100 × 1,024 B` | `µs` | 2,120 | 2,094 | 1,107 (`graptor-q`) |

## Unstable Cells

Cells exceeding ±1.5% Criterion 95% median CI half-width or 8% sample min–max spread:

| Host | Cell | Note |
| --- | --- | --- |
| i7-12700K | 5% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±1.57%, sample range 0.988–1.09 ms (spread 10.0% over 30 samples). |
| i7-12700K | 5% decode K=10, T=64 B (`raptor-q`) | 95% CI ±2.46%, sample range 15.9–17.0 µs (spread 6.4% over 30 samples). |
| i7-12700K | Repair batch 64, K=1,000, T=64 B (`xssnick/raptorq`) | 95% CI ±0.10%, sample range 3.56–3.97 µs (spread 11.1% over 40 samples). |
| i5-1135G7 | 0% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±1.38%, sample range 505–570 µs (spread 11.8% over 30 samples). |
| i5-1135G7 | 0% decode K=100, T=1,024 B (`xssnick/raptorq`) | 95% CI ±1.62%, sample range 11.5–12.5 µs (spread 8.1% over 30 samples). |
| i5-1135G7 | 5% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±1.10%, sample range 1.70–2.06 ms (spread 19.6% over 30 samples). |
| i5-1135G7 | 5% decode K=100, T=64 B (`raptor-q`) | 95% CI ±0.38%, sample range 151–165 µs (spread 9.4% over 30 samples). |
| i5-1135G7 | Prepare K=10, T=1,024 B (`xssnick/raptorq`) | 95% CI ±0.36%, sample range 30.0–32.6 µs (spread 8.5% over 30 samples). |
| i5-1135G7 | Prepare K=1,000, T=1,024 B (`xssnick/raptorq`) | 95% CI ±0.34%, sample range 1.53–1.70 ms (spread 10.3% over 30 samples). |
| i5-1135G7 | Prepare K=56,403, T=64 B (`graptor-q`, cached) | 95% CI ±1.90%, sample range 11.6–12.1 ms (spread 5.1% over 10 samples). |
| i5-1135G7 | Repair batch 64, K=1,000, T=1,024 B (`xssnick/raptorq`) | 95% CI ±0.22%, sample range 24.6–27.2 µs (spread 9.7% over 40 samples). |
| i5-1135G7 | Repair batch 64, K=1,000, T=64 B (`xssnick/raptorq`) | 95% CI ±0.16%, sample range 6.84–7.48 µs (spread 8.9% over 40 samples). |
| i5-1135G7 (`v3_gfni_crypto`) | Prepare K=100, T=64 B (`raptor-q`) | 95% CI ±0.12%, sample range 148–161 µs (spread 9.3% over 30 samples). |

## Caveats & Measurement Details

- Rows where other implementations have lower latency or higher throughput than `raptor-q` (native best tier):
  - Single-block prepare (`K = 10..56,403`), 5%-loss single-block decode, and multi-block object encode/decode: `graptor-q` is faster across all measured geometries on both hosts, and `xssnick/raptorq` is faster at every measured `K <= 1,000`.
  - Against `cberner/raptorq`: `cberner/raptorq` is faster on `K = 10` (`T = 64 B`, `T = 1,024 B`) and `K = 56,403` (`T = 64 B`) cold prepare and 5%-loss decode on both hosts, on `K = 1,000, T = 1,024 B` 5%-loss decode and multi-block object encode on the `i5-1135G7`, and via its cached-plan path at every `K` on single-block prepare. On the `i5-1135G7`, the default `v3_gfni_crypto` build is additionally slower than `cberner/raptorq` cold prepare at `K = 1,000, T = 1,024 B` (matched-tier table).
  - Steady-state repair (`K = 1,000`, 64-symbol batch): `graptor-q` is faster at `T = 1,024 B` on both hosts.
- Encoding-plan caches: `cberner/raptorq` (`SourceBlockEncoder::new`) and `graptor-q` (`WithPlanCache(true)`) keep process-global LRU caches of solved encoding schedules keyed by `K`. Cold columns bypass those caches (`SourceBlockEncodingPlan::generate` / `WithPlanCache(false)`). `raptor-q` has no process-global cache; `ObjectEncoder` reuses one analyzed `gfm::hybrid::Hybrid` schedule across blocks sharing `K'` within the same object.
- Go baselines (`graptor-q v0.2.2`, `xssnick/raptorq v1.6.0`) are linked as one static `c-archive` built with Go `-mod=readonly -trimpath`, constrained to single-threaded execution (`runtime.GOMAXPROCS(1)`, `graptorq.WithConcurrency(1)`). Each Criterion iteration makes one cgo call covering a full encode, decode, or 64-symbol repair batch so FFI transition overhead is amortized; Go GC and slice allocations inside each library remain inside the timed region.
- Every measured case runs a pre-timing parity check (`all_competitors --test`) asserting byte-identical repair symbols and exact decoded source bytes across all measured implementations.
- 5% erasure patterns are generated by `wchannel` `v0.2.0` (`Seed` / `Domain::PatternSupport`) with common random numbers shared across all implementations.
- Harness targets: `benches/codec.rs` (this crate), `benches/competitors.rs` (`raptor-q` vs `cberner/raptorq`), and the dev-only, unpublished `benchmarks/native/` workspace (all four implementations; requires a Go toolchain and C compiler).
- Audit artifacts: [benchmarks/sessions.json](benchmarks/sessions.json), [benchmarks/publish.py](benchmarks/publish.py), and SVG charts under `benchmarks/charts/`.
- Reproduce under the exclusive target CPU lock, pinned to `ETALE_CORE` with ASLR disabled:
  ```sh
  # Build outside the lock (add --features simd512 on AVX-512 hosts)
  cargo bench --manifest-path benchmarks/native/Cargo.toml --bench all_competitors --no-run
  # Run the compiled binary under etale-bench with setarch x86_64 -R, or via:
  just bench native --noplot --save-baseline pub
  # Verify BENCHMARKS.md and charts match benchmarks/sessions.json:
  python3 benchmarks/publish.py --verify
  ```
