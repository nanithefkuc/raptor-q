# Benchmarks

## How to Read These Results

- Host order in every paired cell: `i7-12700K / i5-1135G7` (`-` means not measured).
- Main tables report each host's native best tier: `v3_gfni_crypto` (default features) on the i7-12700K and `v4x` (`--features simd512`) on the i5-1135G7. The matched-tier table isolates `simd512` on the i5-1135G7 within one session.
- Direction: lower latency (`µs`, `ms`, `ns/symbol`) is better; higher throughput (`GiB/s`) is better. Units appear in column headers only.
- Criterion tables report medians (`median.point_estimate`); 95% confidence intervals, sample spreads, per-pattern distributions, and raw metadata live in [benchmarks/sessions.json](benchmarks/sessions.json).
- Control axes separated explicitly below: (1) **plan handling** — cold solve vs explicit pre-built plan (`EncodingPlan::new` / `SourceBlockEncodingPlan::generate`) vs process-global LRU cache; (2) **repair output footprint** — buffered (`64 × T`, matching Go baselines), streaming (reused `1 × T` buffer), and owned (64 fresh `Vec<u8>` packets, matching `cberner/raptorq`); (3) **decode input ownership & layout** — borrowed contiguous, borrowed scattered (`Vec<(u32, Vec<u8>)>`), owned packet handoff (input cloning excluded via Criterion `BatchSize::PerIteration`), and cloned-in-timer.
- Geometry & byte accounting: single-block cases cover `K` source symbols of `T` bytes (`K × T` payload bytes); steady-state repair emits 64 consecutive repair symbols at `K = 1,000` (`64 × T` bytes); multi-block object cases encode/decode `Z = 8` blocks of `K = 100`, `T = 1,024 B` (`F = 819,200` bytes). `GiB/s` uses binary gigabytes (`1,073,741,824 B`).

## Hosts & Provenance

| Host | Microarchitecture | Native Tier | Build | OS | Rust | Revision |
| --- | --- | --- | --- | --- | --- | --- |
| Intel Core i7-12700K | Alder Lake (x86-64-v3 + GFNI) | `v3_gfni_crypto` | default features | Linux 7.2.6-1-cachyos x86_64 | `1.100.1` | `0.1.0` |
| Intel Core i5-1135G7 | Tiger Lake (AVX-512 + GFNI) | `v4x` | `--features simd512` | Linux 7.2.7-arch1-1 x86_64 | `1.100.1` | `0.1.0` |

| Setting | Value |
| --- | --- |
| Execution | One pinned isolated core (`ETALE_CORE=8` / `3`), exclusive target CPU lock, ASLR disabled (`setarch x86_64 -R`) |
| Profile | `[profile.bench]` / `[profile.release]`: thin LTO, `codegen-units = 1` |
| Tier evidence | `tests/backend.rs` with `RAPTOR_Q_REQUIRE_TIER` passed for `v3_gfni_crypto` on both hosts and `v4x` (`--all-features`) on the i5-1135G7 |
| Aggregation | Criterion `median.point_estimate` per case (30 samples for `K <= 1,000`, 10 for `K = 56,403`, 40 for repair batches, 25 for objects); each host from one session |
| Core dependencies | `fgf` 4.5.1, `gfm` 2.3.0, `wchannel` 0.2.1, `criterion` 0.8.2 |
| Benchmarked codecs | `raptor-q` (Rust, MIT, `0.1.0`); `cberner/raptorq` (`raptorq 2.0.2`, Rust, Apache-2.0); `mstephenholl/graptor-q` (`v0.2.2`, Go `1.27.1`, MIT, static c-archive); `xssnick/raptorq` (`v1.6.0`, Go `1.27.1`, MIT, static c-archive) |

## Standalone Encoding-Plan Construction

Direct construction of the symbol-size-independent encoding schedule (`EncodingPlan::new(K)` vs `raptorq::SourceBlockEncodingPlan::generate(K)`). `graptor-q` and `xssnick/raptorq` do not export a standalone plan constructor (`-`).

| `K` | Unit | `raptor-q` | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |
| ---: | --- | ---: | ---: | ---: | ---: |
| 10 | `µs` | 9.62 / 17.8 | 9.74 / 17.5 | - / - | - / - |
| 100 | `µs` | 43.1 / 84.7 | 88.7 / 163 | - / - | - / - |
| 1,000 | `µs` | 630 / 1,092 | 1,026 / 1,754 | - / - | - / - |
| 56,403 | `ms` | 62.8 / 123 | 109 / 185 | - / - | - / - |

## Single-Block Encode: Prepare + First Repair (`K = 10..1,000`)

Construct a single-block encoder over `K × T` bytes and emit repair symbol `ESI = K`. `explicit plan` passes a pre-built plan directly (`SourceBlockEncoder::with_plan` vs `SourceBlockEncoder::with_encoding_plan`), removing global cache lookup overhead; `cached` exercises `cberner/raptorq` and `graptor-q`'s process-global LRU plan caches.

| Symbol Size (`B`) | `K` | `raptor-q` cold (`µs`) | `raptor-q` explicit plan (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` explicit plan (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 10 | 11.0 / 20.8 | 1.97 / 3.86 | 11.8 / 21.2 | 1.96 / 3.63 | 2.02 / 3.60 | 8.64 / 16.1 | 2.27 / 4.58 | 6.00 / 11.9 |
| 64 | 100 | 52.8 / 101 | 9.06 / 17.1 | 103 / 186 | 13.5 / 23.3 | 13.5 / 23.3 | 31.0 / 58.9 | 8.17 / 16.4 | 29.3 / 56.3 |
| 64 | 1,000 | 706 / 1,246 | 85.7 / 167 | 1,166 / 1,981 | 136 / 226 | 136 / 225 | 395 / 678 | 70.8 / 136 | 413 / 760 |
| 1,024 | 10 | 15.2 / 27.5 | 5.31 / 9.80 | 18.7 / 28.4 | 8.50 / 10.1 | 8.53 / 10.4 | 12.7 / 23.5 | 6.36 / 11.6 | 16.0 / 30.0 |
| 1,024 | 100 | 77.5 / 146 | 31.6 / 56.5 | 157 / 241 | 67.9 / 110 | 67.8 / 79.2 | 54.6 / 101 | 30.7 / 55.5 | 67.0 / 132 |
| 1,024 | 1,000 | 1,065 / 1,835 | 360 / 540 | 1,672 / 2,703 | 635 / 936 | 637 / 938 | 628 / 1,099 | 303 / 540 | 786 / 1,536 |

## Steady-State Repair Generation (`K = 1,000`, 64-Symbol Batch)

Emit 64 consecutive repair symbols from an already-prepared encoder at `K = 1,000`. `raptor-q` **buffered** writes all 64 symbols into a preallocated `64 × T` buffer (matching `graptor-q` and `xssnick/raptorq`); **streaming** reuses a single `T`-byte scratch buffer; **owned** allocates 64 independent `Vec<u8>` buffers per batch (matching `cberner/raptorq`'s `repair_packets`).

| Symbol Size (`B`) | Metric | `raptor-q` buffered | `raptor-q` streaming | `raptor-q` owned | `cberner/raptorq` | `graptor-q` | `xssnick/raptorq` |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | Latency (`ns/symbol`) | 46.0 / 84.4 | 46.1 / 83.6 | 75.2 / 135 | 209 / 379 | 67.8 / 134 | 57.5 / 113 |
| 64 | Throughput (`GiB/s`) | 1.30 / 0.707 | 1.29 / 0.713 | 0.793 / 0.440 | 0.285 / 0.157 | 0.879 / 0.443 | 1.04 / 0.529 |
| 1,024 | Latency (`ns/symbol`) | 122 / 187 | 114 / 179 | 154 / 252 | 302 / 580 | 130 / 243 | 191 / 397 |
| 1,024 | Throughput (`GiB/s`) | 7.84 / 5.10 | 8.36 / 5.34 | 6.18 / 3.78 | 3.16 / 1.64 | 7.31 / 3.93 | 5.00 / 2.40 |

![Steady-state repair throughput](benchmarks/charts/repair_throughput.svg)

## Single-Block Lossless Decode (0% Loss, `T = 1,024 B`)

Ingest all `K` source symbols (`ESI = 0..K`) and recover the complete source block with zero erasures. `raptor-q` **scattered** reads from `K` separately heap-allocated `Vec<u8>` buffers matching `cberner/raptorq`'s packet layout; `cberner/raptorq` **owned** excludes packet cloning from timing via Criterion `BatchSize::PerIteration`, whereas **cloned** includes `.cloned()` inside the timer.

| `K` | Metric | `raptor-q` contiguous | `raptor-q` scattered | `cberner/raptorq` owned | `cberner/raptorq` cloned | `graptor-q` | `xssnick/raptorq` |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | Latency (`µs`) | 3.44 / 4.96 | 3.45 / 5.06 | 6.61 / 11.8 | 9.14 / 16.2 | 23.3 / 40.4 | 7.06 / 11.6 |
| 100 | Throughput (`GiB/s`) | 27.7 / 19.2 | 27.6 / 18.8 | 14.4 / 8.09 | 10.4 / 5.89 | 4.10 / 2.36 | 13.5 / 8.22 |
| 1,000 | Latency (`µs`) | 46.9 / 69.4 | 47.8 / 72.2 | 90.5 / 151 | 133 / 225 | 252 / 504 | 93.0 / 160 |
| 1,000 | Throughput (`GiB/s`) | 20.3 / 13.7 | 20.0 / 13.2 | 10.5 / 6.30 | 7.17 / 4.25 | 3.78 / 1.89 | 10.3 / 5.98 |

![Lossless decode throughput](benchmarks/charts/lossless_decode.svg)

## Single-Block Lossy Decode — Uniform Fixed-Weight Erasures (5% nominal, `K = 10..1,000`)

Drop `max(1, floor(K / 20))` source symbols via uniform fixed-weight sampling without replacement (`wchannel` deterministic CRN RNG), feed the surviving source symbols plus repair symbols (`lost + 2` available), and recover the full source block. `cberner/raptorq` **owned** transfers pre-cloned packets via `BatchSize::PerIteration`; **cloned** clones packets inside the timer.

| Symbol Size (`B`) | `K` | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 10 | 12.1 / 22.1 | 11.1 / 20.1 | 11.2 / 20.0 | 5.97 / 11.1 | 6.17 / 12.1 |
| 64 | 100 | 52.9 / 99.1 | 94.6 / 171 | 97.2 / 175 | 26.2 / 51.0 | 30.7 / 58.6 |
| 64 | 1,000 | 716 / 1,251 | 1,083 / 1,823 | 1,094 / 1,852 | 306 / 594 | 408 / 748 |
| 1,024 | 100 | 75.0 / 136 | 151 / 228 | 154 / 236 | 72.2 / 129 | 70.0 / 135 |
| 1,024 | 1,000 | 1,083 / 1,807 | 1,771 / 2,623 | 1,821 / 2,727 | 1,016 / 1,989 | 826 / 1,616 |

![5% erasure decode latency](benchmarks/charts/decode_5pct.svg)

## Multi-Pattern Decode Distribution (Uniform Fixed-Weight Erasures, 5% nominal)

Across-pattern latency distribution (`p50`, `p95`, worst-case `max`) over independent deterministic `wchannel` fixed-weight erasure patterns (`K = 10` covers all 10 single-symbol erasures; `K = 100` uses 128 patterns; `K = 1,000` uses 64; `K = 56,403` uses 16; `8 × 100 × 1,024 B` uses 32 independent multi-block objects). Every implementation received the exact same pattern sequence (`lost + 2` repairs per block), with `cberner/raptorq` packet cloning excluded from timing. All measured implementations achieved **100% decoding success** across every pattern (`442/442` total across single- and multi-block sweeps; `394/394` for `xssnick/raptorq`).

| Workload | Patterns | Stat | Unit | `raptor-q` | `cberner/raptorq` owned | `graptor-q` | `xssnick/raptorq` |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |
| `K = 10, T = 64 B` (exhaustive 1 lost) | 10 | p50 | `µs` | 12.6 / 23.3 | 11.2 / 19.4 | 5.61 / 10.8 | 6.07 / 11.9 |
| `K = 10, T = 64 B` (exhaustive 1 lost) | 10 | p95 | `µs` | 14.9 / 26.3 | 11.3 / 19.7 | 5.73 / 11.0 | 6.59 / 12.8 |
| `K = 10, T = 64 B` (exhaustive 1 lost) | 10 | max | `µs` | 14.9 / 26.3 | 11.3 / 19.7 | 5.73 / 11.0 | 6.59 / 12.8 |
| `K = 100, T = 64 B` (5 lost) | 128 | p50 | `µs` | 72.1 / 128 | 110 / 188 | 25.7 / 50.2 | 35.7 / 67.9 |
| `K = 100, T = 64 B` (5 lost) | 128 | p95 | `µs` | 76.5 / 137 | 116 / 195 | 30.8 / 55.2 | 39.5 / 74.4 |
| `K = 100, T = 64 B` (5 lost) | 128 | max | `µs` | 82.7 / 143 | 117 / 199 | 34.4 / 65.6 | 44.1 / 80.0 |
| `K = 100, T = 1,024 B` (5 lost) | 128 | p50 | `µs` | 102 / 168 | 158 / 249 | 94.9 / 161 | 77.0 / 149 |
| `K = 100, T = 1,024 B` (5 lost) | 128 | p95 | `µs` | 108 / 176 | 167 / 261 | 103 / 182 | 82.3 / 158 |
| `K = 100, T = 1,024 B` (5 lost) | 128 | max | `µs` | 112 / 179 | 169 / 267 | 110 / 190 | 91.1 / 164 |
| `K = 1,000, T = 64 B` (50 lost) | 64 | p50 | `µs` | 722 / 1,267 | 1,077 / 1,814 | 331 / 644 | 416 / 803 |
| `K = 1,000, T = 64 B` (50 lost) | 64 | p95 | `µs` | 739 / 1,292 | 1,092 / 1,834 | 354 / 684 | 440 / 836 |
| `K = 1,000, T = 64 B` (50 lost) | 64 | max | `µs` | 925 / 1,621 | 1,095 / 1,851 | 362 / 689 | 738 / 1,351 |
| `K = 1,000, T = 1,024 B` (50 lost) | 64 | p50 | `µs` | 1,110 / 1,893 | 1,785 / 2,619 | 1,146 / 2,105 | 842 / 1,647 |
| `K = 1,000, T = 1,024 B` (50 lost) | 64 | p95 | `µs` | 1,133 / 1,964 | 1,802 / 2,647 | 1,166 / 2,166 | 876 / 1,803 |
| `K = 1,000, T = 1,024 B` (50 lost) | 64 | max | `µs` | 1,137 / 2,015 | 1,802 / 2,698 | 1,210 / 2,270 | 885 / 1,834 |
| `K = 56,403, T = 64 B` (2,820 lost) | 16 | p50 | `ms` | 65.5 / 129 | 114 / 195 | 38.5 / 66.7 | - / - |
| `K = 56,403, T = 64 B` (2,820 lost) | 16 | p95 | `ms` | 66.6 / 132 | 116 / 197 | 41.0 / 69.5 | - / - |
| `K = 56,403, T = 64 B` (2,820 lost) | 16 | max | `ms` | 66.6 / 132 | 116 / 197 | 41.0 / 69.5 | - / - |
| Object `8 × 100 × 1,024 B` (5 lost/blk) | 32 | p50 | `µs` | 952 / 1,608 | 1,472 / 2,142 | 674 / 1,330 | - / - |
| Object `8 × 100 × 1,024 B` (5 lost/blk) | 32 | p95 | `µs` | 976 / 1,680 | 1,567 / 2,305 | 786 / 1,548 | - / - |
| Object `8 × 100 × 1,024 B` (5 lost/blk) | 32 | max | `µs` | 1,003 / 1,687 | 1,580 / 2,310 | 789 / 1,588 | - / - |

## Maximum RFC Block Size (`K = 56,403`, `T = 64 B`, 3.44 MiB)

`xssnick/raptorq` is omitted (`-`) at `K = 56,403`.

| Operation | `raptor-q` cold (`ms`) | `raptor-q` explicit plan (`ms`) | `cberner/raptorq` cold / owned (`ms`) | `cberner/raptorq` explicit / cloned (`ms`) | `cberner/raptorq` cached (`ms`) | `graptor-q` cold (`ms`) | `graptor-q` cached (`ms`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Prepare + first repair | 63.0 / 127 | 5.80 / 11.0 | 118 / 198 | 11.3 / 18.1 | 11.3 / 18.2 | 30.7 / 53.4 | 4.58 / 11.4 |
| Decode (5% fixed-weight, 2,820 lost) | 64.1 / 127 | - / - | 114 / 193 | 114 / 194 | - / - | 39.1 / 68.3 | - / - |

## Multi-Block Object Codec (`Z = 8`, `K = 100`, `T = 1,024 B`, `F = 800 KiB`)

All three object encoders amortize one freshly constructed plan across the eight equal-sized blocks within that object: `raptor-q` (`ObjectEncoder`) compiles one `EncodingPlan` per distinct `K'`; `cberner/raptorq` (`Encoder::new`) generates one local `SourceBlockEncodingPlan` and reuses it across consecutive equal-`K` blocks (not a process-global cache); `graptor-q` uses a fresh per-object `PlanCache`. `raptor-q` writes all 8 repair symbols into a preallocated `8 × 1,024 B` buffer matching `graptor-q`. `xssnick/raptorq` exposes a single-block API only (`-`).

| Operation | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Encode (8 blocks + 1 repair/block) | 332 / 582 | 612 / 801 | - / - | 276 / 492 | - / - |
| Decode (5% erasure per block) | 947 / 1,592 | 1,384 / 2,153 | 1,421 / 2,245 | 588 / 1,115 | - / - |

![Multi-block object codec latency](benchmarks/charts/object_codec.svg)

## Reference MTU Geometry (`T = 1,280 B`) & Unmodified Upstream Cross-Check

Matches upstream `cberner/raptorq 2.0.2`'s `T = 1,280 B` `roundtrip_benchmark` geometry: single-block encode (cold, explicit plan, cached) and 100% repair-only decode (`K + 4` repair symbols starting at `ESI = K`).

| `K` | `raptor-q` cold (`µs`) | `raptor-q` explicit plan (`µs`) | `cberner/raptorq` cold (`µs`) | `cberner/raptorq` explicit plan (`µs`) | `cberner/raptorq` cached (`µs`) | `graptor-q` cold (`µs`) | `graptor-q` cached (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 16.8 / 29.7 | 6.26 / 11.1 | 20.3 / 26.7 | 10.3 / 9.03 | 10.3 / 8.95 | 13.7 / 25.2 | 7.54 / 14.0 | 19.1 / 35.4 |
| 100 | 79.4 / 148 | 37.7 / 60.1 | 172 / 228 | 83.2 / 64.7 | 83.1 / 64.3 | 60.3 / 108 | 36.4 / 65.4 | 78.4 / 150 |
| 1,000 | 1,168 / 1,930 | 463 / 764 | 1,858 / 2,591 | 1,011 / 827 | 1,011 / 827 | 704 / 1,237 | 378 / 677 | 899 / 1,782 |

| Repair-only decode (`K + 4` repairs) | `raptor-q` (`µs`) | `cberner/raptorq` owned (`µs`) | `cberner/raptorq` cloned (`µs`) | `graptor-q` (`µs`) | `xssnick/raptorq` (`µs`) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| `K = 10` | 18.6 / 33.4 | 21.4 / 33.1 | 21.8 / 33.0 | 22.4 / 41.6 | 17.6 / 33.9 |
| `K = 100` | 103 / 170 | 185 / 280 | 189 / 285 | 142 / 253 | 110 / 213 |
| `K = 1,000` | 1,304 / 2,277 | 1,875 / 3,101 | 1,938 / 3,242 | 1,472 / 2,942 | 1,463 / 2,849 |

Unmodified upstream `raptorq 2.0.2` (`cargo bench --features benchmarking --bench roundtrip_benchmark`, upstream default Cargo profile without thin LTO / `codegen-units = 1`), run on the same pinned cores in the same sessions:

| Upstream `roundtrip_benchmark` case (`T = 1,280 B`) | Upstream `raptorq 2.0.2` (`µs`) | This harness `cberner/raptorq` (`µs`) |
| --- | ---: | ---: |
| `encode/with_plan`, `K = 10` | 12.4 / 12.3 | 10.3 / 9.03 |
| `encode/with_plan`, `K = 100` | 67.0 / 95.5 | 83.2 / 64.7 |
| `encode/with_plan`, `K = 1,000` | 1,301 / 1,953 | 1,011 / 827 |
| `encode/cached_plan`, `K = 10` | 10.3 / 12.2 | 10.3 / 8.95 |
| `encode/cached_plan`, `K = 100` | 83.7 / 96.3 | 83.1 / 64.3 |
| `encode/cached_plan`, `K = 1,000` | 1,299 / 1,959 | 1,011 / 827 |
| `decode/repair_only`, `K = 10` | 21.9 / 31.7 | 21.8 / 33.0 |
| `decode/repair_only`, `K = 100` | 201 / 302 | 189 / 285 |
| `decode/repair_only`, `K = 1,000` | 2,181 / 3,223 | 1,938 / 3,242 |

## Per-Operation Heap Allocations

Exact per-operation heap allocation counts and total allocated bytes measured by `benchmarks/native/src/bin/alloc_profile.rs` after one warm-up call. Rust implementations (`raptor-q`, `cberner/raptorq`) are counted via a thread-local `#[global_allocator]` wrapping `std::alloc::System` (`alloc` + `alloc_zeroed` + `realloc`); Go implementations (`graptor-q`, `xssnick/raptorq`) are sampled via `runtime.ReadMemStats` (`Mallocs` and `TotalAlloc`). Values shown from the `i7-12700K` run (identical Rust counts on `i5-1135G7`; both hosts recorded in [benchmarks/sessions.json](benchmarks/sessions.json)).

| Operation | `raptor-q` | `cberner/raptorq` | `graptor-q` (Go) | `xssnick/raptorq` (Go) |
| --- | ---: | ---: | ---: | ---: |
| Plan build `K = 100` | 342 (205.3 KiB) | 269 (374.8 KiB) | - | - |
| Plan build `K = 1,000` | 728 (1.96 MiB) | 3,363 (3.55 MiB) | - | - |
| Plan build `K = 56,403` | 125,456 (108.19 MiB) | 166,571 (221.61 MiB) | - | - |
| Prepare cold `K = 100, T = 64 B` | 297 (180.8 KiB) | 274 (390.2 KiB) | 9 (25.5 KiB) | 6 (17.9 KiB) |
| Prepare cold `K = 1,000, T = 1,024 B` | 673 (4.68 MiB) | 3,368 (5.58 MiB) | 10 (1.18 MiB) | 7 (2.06 MiB) |
| Prepare cold `K = 56,403, T = 64 B` | 125,384 (92.82 MiB) | 166,576 (228.99 MiB) | 10 (9.35 MiB) | - |
| Prepare explicit plan / cached `K = 100, T = 64 B` | 5 (11.4 KiB) | 5 (15.4 KiB) | 4 (12.1 KiB) | - |
| Prepare explicit plan / cached `K = 1,000, T = 1,024 B` | 5 (1.13 MiB) | 5 (2.03 MiB) | 4 (1.08 MiB) | - |
| Prepare explicit plan / cached `K = 56,403, T = 64 B` | 5 (3.97 MiB) | 5 (7.38 MiB) | 4 (4.80 MiB) | - |
| Repair 64× `T = 64 B` (buffered / streaming / Go) | 0 (0 B) | - | 0 (0 B) | 64 (4.0 KiB) |
| Repair 64× `T = 64 B` (owned packets) | 65 (6.0 KiB) | 69 (7.9 KiB) | - | - |
| Repair 64× `T = 1,024 B` (buffered / streaming / Go) | 0 (0 B) | - | 0 (0 B) | 64 (64.0 KiB) |
| Repair 64× `T = 1,024 B` (owned packets) | 65 (66.0 KiB) | 69 (67.9 KiB) | - | - |
| 0% decode `K = 100, T = 1,024 B` (owned handoff) | 2 (100.0 KiB) | 8 (103.7 KiB) | 17 (497.0 KiB) | 3 (104.3 KiB) |
| 0% decode `K = 1,000, T = 1,024 B` (owned handoff) | 2 (1000.1 KiB) | 12 (1.02 MiB) | 26 (5.00 MiB) | 3 (1001.2 KiB) |
| 0% decode `K = 1,000, T = 1,024 B` (`cberner` cloned) | - | 1,012 (2.00 MiB) | - | - |
| 5% decode `K = 100, T = 64 B` (owned handoff) | 297 (183.2 KiB) | 281 (393.5 KiB) | 42 (42.8 KiB) | 8 (9.7 KiB) |
| 5% decode `K = 1,000, T = 1,024 B` (owned handoff) | 678 (4.74 MiB) | 3,391 (5.62 MiB) | 583 (6.68 MiB) | 14 (1.06 MiB) |
| 5% decode `K = 56,403, T = 64 B` (owned handoff) | 125,679 (92.17 MiB) | 166,694 (231.69 MiB) | 2,611 (64.67 MiB) | - |
| Object encode `8 × 100 × 1,024 B` | 372 (2.03 MiB) | 314 (2.17 MiB) | 45 (1.10 MiB) | - |
| Object 5% decode `8 × 100 × 1,024 B` (owned handoff) | 2,407 (4.43 MiB) | 2,283 (6.22 MiB) | 355 (5.07 MiB) | - |

## Matched Tiers on the i5-1135G7: `simd512`

Same session, same host (`Intel Core i5-1135G7`, `ETALE_CORE=3`). `v3_gfni_crypto` is the default feature build; `v4x` enables `--features simd512`. Competitor comparisons use matched control arms (`cberner_explicit_plan` for explicit-plan prepare, `cberner_owned` for decode, buffered repair against Go and owned repair against `cberner/raptorq`).

| Workload | Unit | `raptor-q`, `v3_gfni_crypto` | `raptor-q`, `v4x` | Fastest competitor |
| --- | --- | ---: | ---: | ---: |
| Plan build `K = 1,000` | `µs` | 1,085 | 1,092 | 1,754 (`cberner/raptorq`) |
| Prepare (cold) `K = 100, T = 64 B` | `µs` | 98.5 | 101 | 56.3 (`xssnick/raptorq`) |
| Prepare (explicit plan) `K = 100, T = 64 B` | `µs` | 17.7 | 17.1 | 16.4 (`graptor-q` cached) |
| Prepare (cold) `K = 1,000, T = 64 B` | `µs` | 1,243 | 1,246 | 678 (`graptor-q` cold) |
| Prepare (explicit plan) `K = 1,000, T = 64 B` | `µs` | 172 | 167 | 136 (`graptor-q` cached) |
| Prepare (cold) `K = 56,403, T = 64 B` | `ms` | 128 | 127 | 53.4 (`graptor-q` cold) |
| Prepare (explicit plan) `K = 56,403, T = 64 B` | `ms` | 11.9 | 11.0 | 11.4 (`graptor-q` cached) |
| Prepare (cold) `K = 1,000, T = 1,024 B` | `µs` | 1,862 | 1,835 | 1,099 (`graptor-q` cold) |
| Prepare (explicit plan) `K = 1,000, T = 1,024 B` | `µs` | 661 | 540 | 540 (`graptor-q` cached) |
| Repair buffered `K = 1,000, T = 64 B` | `ns/symbol` | 86.7 | 84.4 | 113 (`xssnick/raptorq`) |
| Repair owned `K = 1,000, T = 64 B` | `ns/symbol` | 138 | 135 | 379 (`cberner/raptorq`) |
| Repair buffered `K = 1,000, T = 1,024 B` | `ns/symbol` | 217 | 187 | 243 (`graptor-q`) |
| Repair owned `K = 1,000, T = 1,024 B` | `ns/symbol` | 279 | 252 | 580 (`cberner/raptorq`) |
| 0% decode scattered `K = 1,000, T = 1,024 B` | `µs` | 71.9 | 72.2 | 151 (`cberner/raptorq` owned) |
| 5% decode `K = 1,000, T = 1,024 B` | `µs` | 1,914 | 1,807 | 1,616 (`xssnick/raptorq`) |
| 5% decode `K = 56,403, T = 64 B` | `ms` | 130 | 127 | 68.3 (`graptor-q`) |
| `T = 1,280 B` encode explicit `K = 1,000` | `µs` | 820 | 764 | 677 (`graptor-q` cached) |
| `T = 1,280 B` repair-only decode `K = 1,000` | `µs` | 2,313 | 2,277 | 2,849 (`xssnick/raptorq`) |
| Object encode `8 × 100 × 1,024 B` | `µs` | 621 | 582 | 492 (`graptor-q`) |
| Object 5% decode `8 × 100 × 1,024 B` | `µs` | 1,655 | 1,592 | 1,115 (`graptor-q`) |

## Unstable Cells

Cells exceeding ±1.5% Criterion 95% median CI half-width or 8% sample min–max spread:

| Host | Cell | Note |
| --- | --- | --- |
| i7-12700K | 5% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±2.56%, sample range 0.968–1.05 ms (spread 8.5% over 30 samples). |
| i7-12700K | Repair batch 64, K=1,000, T=64 B (`xssnick/raptorq`) | 95% CI ±0.17%, sample range 3.55–3.91 µs (spread 9.6% over 40 samples). |
| i7-12700K | T=1,280 B repair-only decode K=100 (`raptor-q`) | 95% CI ±2.90%, sample range 99.5–107 µs (spread 7.0% over 30 samples). |
| i5-1135G7 | 0% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±1.33%, sample range 482–529 µs (spread 9.3% over 30 samples). |
| i5-1135G7 | 5% decode K=1,000, T=1,024 B (`graptor-q`) | 95% CI ±0.59%, sample range 1.87–2.19 ms (spread 15.7% over 30 samples). |
| i5-1135G7 | Plan build K=100 (`cberner/raptorq`) | 95% CI ±6.65%, sample range 162–188 µs (spread 15.6% over 30 samples). |
| i5-1135G7 | Prepare K=100, T=1,024 B (`cberner/raptorq`, cold) | 95% CI ±0.12%, sample range 241–267 µs (spread 11.0% over 30 samples). |
| i5-1135G7 | Prepare K=10, T=1,024 B (`graptor-q`, cold) | 95% CI ±0.26%, sample range 21.6–24.0 µs (spread 10.3% over 30 samples). |
| i5-1135G7 | Prepare K=1,000, T=64 B (`cberner/raptorq`, cached) | 95% CI ±0.38%, sample range 222–276 µs (spread 24.1% over 30 samples). |
| i5-1135G7 | Prepare K=100, T=64 B (`cberner/raptorq`, cold) | 95% CI ±0.06%, sample range 186–202 µs (spread 8.5% over 30 samples). |
| i5-1135G7 | Repair batch 64, K=1,000, T=1,024 B (`xssnick/raptorq`) | 95% CI ±0.29%, sample range 22.4–25.9 µs (spread 14.1% over 40 samples). |
| i5-1135G7 | T=1,280 B repair-only decode K=10 (`graptor-q`) | 95% CI ±0.50%, sample range 40.9–44.2 µs (spread 8.0% over 30 samples). |
| i5-1135G7 | T=1,280 B repair-only decode K=100 (`graptor-q`) | 95% CI ±0.69%, sample range 243–290 µs (spread 18.7% over 30 samples). |
| i5-1135G7 | T=1,280 B repair-only decode K=1,000 (`graptor-q`) | 95% CI ±1.23%, sample range 2.79–3.14 ms (spread 11.8% over 30 samples). |
| i5-1135G7 | T=1,280 B encode K=100 (`cberner/raptorq`, cold) | 95% CI ±1.12%, sample range 227–253 µs (spread 11.6% over 30 samples). |
| i5-1135G7 | T=1,280 B encode K=10 (`graptor-q`, cold) | 95% CI ±0.10%, sample range 23.8–25.8 µs (spread 8.2% over 30 samples). |
| i5-1135G7 (`v3_gfni_crypto`) | T=1,280 B repair-only decode K=100 (`raptor-q`) | 95% CI ±2.67%, sample range 182–198 µs (spread 7.9% over 30 samples). |

## Caveats & Measurement Details

- Competitor leads (native best tier; see tables above for exact cells): `graptor-q` has lower latency on cold single-block prepare (`K = 10..56,403`), cached prepare (`K = 100, 1,000` at `T = 64 B` on both hosts, `K = 56,403` on the `i7-12700K`, `K = 100` at `T = 1,024 B` on both hosts, `K = 1,000` at `T = 1,024 B` on the `i7-12700K`, `K = 1,000` at `T = 1,280 B` on both hosts, and `K = 100` at `T = 1,280 B` on the `i7-12700K`), single-block 5% erasure decode (`T = 64 B` on both hosts, `T = 1,024 B` at `K = 100` on both hosts and `K = 1,000` on the `i7-12700K`), and multi-block object encode/decode; `xssnick/raptorq` has lower latency on `K <= 1,000` cold prepare (`T = 64 B` on both hosts, `K = 100, 1,000` at `T = 1,024 B`, and `T = 1,280 B` at `K = 1,000` on both hosts plus `K = 100` on the `i7-12700K`), `K <= 1,000` 5% erasure decode on both hosts, and `T = 1,280 B` repair-only decode at `K = 10` on the `i7-12700K`; `cberner/raptorq` has lower latency at `K = 10` on the `i5-1135G7` for plan build, explicit-plan/cached prepare (`T = 64 B` and `T = 1,280 B`), cold `T = 1,280 B` prepare, and `T = 1,280 B` repair-only decode, at `K = 10, T = 64 B` explicit-plan prepare on the `i7-12700K`, and on 5% erasure decode at `K = 10, T = 64 B` on both hosts.
- Multi-pattern tail latency (`max`): `raptor-q` and `xssnick/raptorq` expose streaming per-symbol decode interfaces that attempt to solve once `K` symbols arrive and resolve again when an erasure pattern is rank-deficient at `K` and needs `K + 1` symbols (seen in the `K = 1,000, T = 64 B` worst-case cell). `raptor-q` incrementally reduces the arriving `K + 1` row against its cached sparse pivots and updates the dense LU factors in place (`gfm::Hybrid::resolve_into`) rather than rebuilding the sparse schedule from scratch; `cberner/raptorq` (`SourceBlockDecoder::decode(iter)`) and `graptor-q` (`AddSymbol` followed by one `Decode()`) ingest all `K + 2` supplied symbols before running a single solve.
- Owned vs cloned decode inputs: `cberner/raptorq` consumes owned `EncodingPacket` (`Vec<u8>`) instances. The `owned` columns exclude `.clone()` via Criterion `BatchSize::PerIteration` (while keeping decoder construction and teardown inside the timer, matching `raptor-q`), whereas `cloned` retains `.cloned()` inside the timer to reflect callers that keep packet copies. The `raptor-q` scattered column reads borrowed slices from separately allocated `Vec<u8>` buffers to match `cberner/raptorq`'s heap memory layout.
- Encoding-plan handling: `cberner/raptorq` (`SourceBlockEncoder::new`) and `graptor-q` (default `NewBlockEncoder`) use process-global LRU plan caches keyed by `K`, while `cberner/raptorq`'s `Encoder::new` builds one local `SourceBlockEncodingPlan` reused across consecutive equal-`K` blocks within that object. `raptor-q` has no process-global cache; callers opt in explicitly via `EncodingPlan::new(K)` + `SourceBlockEncoder::with_plan`, and `ObjectEncoder` compiles one `EncodingPlan` per distinct `K'` per object.
- Upstream `raptorq 2.0.2` cross-check: unmodified `roundtrip_benchmark` runs with upstream `Cargo.toml`'s default bench profile (no thin LTO or `codegen-units = 1`), whereas `benchmarks/native/Cargo.toml` sets `lto = "thin", codegen-units = 1` uniformly for all Rust code in the harness.
- Allocation accounting: Rust allocation counts come from a `#[global_allocator]` wrapping `std::alloc::System` (`alloc` + `alloc_zeroed` + `realloc`, excluding one-time warmup); Go counts come from `runtime.ReadMemStats` (`Mallocs` and `TotalAlloc` deltas averaged over synchronous single-threaded calls under `GOMAXPROCS=1`). The two runtime allocators are not directly equivalent in allocator metadata or pooling behavior.
- Go baselines (`graptor-q v0.2.2`, `xssnick/raptorq v1.6.0`) are linked as one static `c-archive` built with Go `-mod=readonly -trimpath`, constrained to single-threaded execution (`runtime.GOMAXPROCS(1)`, `graptorq.WithConcurrency(1)`). Each Criterion iteration makes one cgo call covering a full encode, decode, or 64-symbol repair batch so FFI transition overhead is amortized.
- Parity verification: every Criterion case (`all_competitors --test`, including both initial and high-ESI repair batches and all cold/explicit/cached/object paths) and every pattern in `pattern_sweep` asserts byte-identical repair symbols and exact decoded source bytes across all measured implementations before timing.
- Erasure generation: uniform fixed-weight erasures without replacement use `wchannel` `v0.2.1` (`Seed` / `Domain::PatternSupport`) deterministic common random numbers shared across all implementations; no Markov bursts, AWGN, or fading models are invoked in these controlled microbenchmarks.
- Harness targets: `benches/codec.rs` (this crate), `benches/competitors.rs` (`raptor-q` vs `cberner/raptorq`), and the dev-only, unpublished `benchmarks/native/` workspace (`all_competitors`, `pattern_sweep`, `alloc_profile`; requires a Go toolchain and C compiler).
- Audit artifacts: [benchmarks/sessions.json](benchmarks/sessions.json), [benchmarks/publish.py](benchmarks/publish.py), and SVG charts under `benchmarks/charts/`.
- Reproduce under the exclusive target CPU lock, pinned to `ETALE_CORE` with ASLR disabled:
  ```sh
  # Build outside the lock (add --features simd512 on AVX-512 hosts)
  cargo bench --manifest-path benchmarks/native/Cargo.toml --bench all_competitors --no-run
  cargo build --manifest-path benchmarks/native/Cargo.toml --release --bins
  # Run under etale-bench with setarch x86_64 -R:
  just bench native --noplot --save-baseline pub
  benchmarks/native/target/release/pattern_sweep
  benchmarks/native/target/release/alloc_profile
  # Verify BENCHMARKS.md and charts match benchmarks/sessions.json:
  python3 benchmarks/publish.py --verify
  ```
