# Benchmarks

Criterion groups in `benches/codec.rs`. Unless noted, numbers come from
`cargo bench -- --quick` (fast mode, ±5%) on the development host; treat
them as scale indicators, not records — full runs accompany any
performance change.

## Baseline — initial implementation

Host: Intel Core Ultra 7 258V, Linux x86-64, release profile, default
features (runtime-dispatched `fgf` backend).

| Group | Case | Baseline | After `gfm` perf/hybrid-scheduler |
| --- | --- | --- | --- |
| prepare (T=64, new + first repair) | K=10 | 34 µs | 29 µs |
| | K=100 | 597 µs | 260 µs |
| | K=1000 | 28.9 ms | 5.1 ms |
| | K=56403 | 297 s | 1.91 s |
| repair (steady state, K=1000) | T=64 | 82 ns/symbol | 80 ns/symbol |
| | T=1024 | 199 ns/symbol | 188 ns/symbol |
| decode (T=64, 5% loss, repairs to completion) | K=10 | 30 µs | 26 µs |
| | K=100 | 567 µs | 278 µs |
| | K=1000 | 27 ms | 5.2 ms |

## Notes

- Repair generation is XOR-gather bound (82 ns at T=64) and meets the
  steady-state zero-allocation contract (`tests/zero_alloc.rs`).
- `prepare/56403` was quadratic-in-`L` inside `gfm::Hybrid`'s generic
  sparse scheduler (per-iteration weight recounts and row scans, plus
  one full-length merge per pivot on the dense HDPC rows). The fix —
  incremental weights, deferred dense rows, bucketed selection, and a
  column-to-row index — landed in `gfm` behind its own measured change
  (`gfm` `perf/hybrid-scheduler`); this crate now pushes its HDPC rows
  as deferred equations. The frozen differential fixtures pass
  byte-identically before and after, proving the schedule change is
  answer-invariant. Strategy-by-strategy measurements live in `gfm`'s
  `BENCHMARKS.md`.
- The decoder re-solves the full system once per newly-sufficient push;
  completions at realistic overhead cost one to three solves.

## Comparison against `cberner/raptorq` (reference implementation)

Pinned at `83cf194` (v2.0.1, Apache-2.0); re-measured after `gfm`'s second
scheduling round. Same host, same release profile,
one harness binary, max of three runs per number (`T = 64`, single source
block; decode keeps 95% of source symbols and repairs to completion).
Harness methodology mirrors both APIs' natural use.

| Metric | K | `raptor-q` | `raptorq` | Ratio |
| --- | --- | --- | --- | --- |
| prepare | 100 | 357 µs | 186 µs | 1.9x slower |
| prepare | 1000 | 4.7 ms | 1.5 ms | 3.1x slower |
| prepare | 56403 | 1.52 s | 0.131 s | 12x slower |
| repair/symbol | 100 | 93 ns | 117 ns | 1.3x faster |
| repair/symbol | 56403 | 346 ns | 490 ns | 1.4x faster |
| decode | 1000 | 4.5 ms | 1.5 ms | 3.1x slower |
| decode | 56403 | 1.47 s | 0.136 s | 11x slower |

Correctness parity: repair symbols are **byte-identical** at identical
ESIs for K = 100, 1000, and 56403, and each library decodes the other's
repair packets to the exact source block. This upgrades the frozen-oracle
guarantee from "independent implementation of the same RFC text" to
agreement with a second, independent, production implementation.

The remaining prepare/decode gap is in `gfm`'s dense phase and scheduling
overheads (their `pi_solver` runs packed-word binary elimination; `gfm`'s
`Ple` carries byte matrices with 32-byte pitch to keep payload operations
SIMD-shaped). Closing it is upstream `gfm` work with its own measured
change; repair generation — the steady-state packet path — already leads.

After `gfm`'s second scheduling round (coefficient-free binary rows,
edge cache, folded weights, batched deferred release — see `gfm`'s
`BENCHMARKS.md`), the gap at max K narrowed from 18x to ~12x and repair
generation leads at every size. The remaining prepare/decode cost is
`gfm`'s u32-per-column GF(2) row representation versus the reference's
packed 64-column words.
