# Benchmarks

Criterion groups in `benches/codec.rs`. Unless noted, numbers come from
`cargo bench -- --quick` (fast mode, ±5%) on the development host; treat
them as scale indicators, not records — full runs accompany any
performance change.

## Baseline — initial implementation

Host: Intel Core Ultra 7 258V, Linux x86-64, release profile, default
features (runtime-dispatched `fgf` backend).

| Group | Case | Time |
| --- | --- | --- |
| prepare (T=64, new + first repair) | K=10 | 34 µs |
| | K=100 | 597 µs |
| | K=1000 | 28.9 ms |
| | K=56403 | 297 s |
| repair (steady state, K=1000) | T=64 | 82 ns/symbol |
| | T=1024 | 199 ns/symbol |
| decode (T=64, 5% loss, repairs to completion) | K=10 | 30 µs |
| | K=100 | 567 µs |
| | K=1000 | 27 ms |

## Notes

- Repair generation is XOR-gather bound (82 ns at T=64) and meets the
  steady-state zero-allocation contract (`tests/zero_alloc.rs`).
- `prepare/56403` is quadratic-in-`L` inside `gfm::Hybrid`'s generic
  sparse scheduler, not in this crate: every scheduling iteration
  recounts the active weight of all rows, and the `H` dense HDPC rows
  carry `K'+S` entries each (~0.9 M live entries at maximum `K'`), so
  the recount dominates at ~10¹⁰ row touches. Small and medium `K` are
  unaffected. Fixing this is `gfm`'s scheduler (incremental weight
  maintenance / row-deferral metadata) and must land there behind its
  own measured change; the decoder's correctness does not depend on the
  schedule.
- The decoder re-solves the full system once per newly-sufficient push;
  completions at realistic overhead cost one to three solves.
