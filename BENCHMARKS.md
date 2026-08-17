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
