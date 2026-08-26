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

## HDPC rows built without sorting

`hdpc::rows()` emitted each row's `(column, coefficient)` pairs in
descending-column order during the right-to-left recurrence, appended the
identity column at the end, then sorted each row ascending. Because the
walked columns are strictly descending and every identity column `kp_s + i`
exceeds them all, prepending the identity before the walk and reversing in
place produces exactly the same ascending output — byte-identical under the
frozen `hdpc_rows_match_oracle_fingerprints` oracle. (A first attempt kept
the identity last and reversed naively; the same fingerprint guard rejected
it before landing.) Row vectors also reserve their exact final capacity
(`kp_s + 1` entries), removing the growth reallocations — roughly 15 MB of
tuple churn per call at `K' = 56403`.

Paired criterion medians against the saved pre-change baseline (`--quick`,
pinned CPU, calm windows; the session's noise band was ±5–8%):

| Case | sorted | reversed | change |
| --- | ---: | ---: | ---: |
| prepare/56403 | 485.9 ms | 466.8 ms | −3.9% |
| prepare/1000 | 1.983 ms | 1.870 ms | −5.4% |
| prepare/100 | 135.5 µs | 123.5 µs | −8.8% |
| decode/1000 | 2.147 ms | 1.965 ms | −8.7% |
| decode/10 | 22.7 µs | 20.8 µs | −8.5% |
| repair/64 (control) | 93.2 ns | 89.2 ns | within noise |

Decode gains exceed prepare gains because decoder construction rebuilds the
rows for every new block; repair generation is untouched by construction.
The remaining profile share of HDPC construction is now the scalar
alpha-recurrence walk itself (<1%).

## Decoder duplicate detection: open-addressed index

The decoder indexed accepted ESIs in a sorted `Vec<(u32, u32)>`;
`partition_point` + `insert` made every out-of-order arrival shift half the
vector on average — O(n²) memmove over a full ingest. Replaced by an
insert-only open-addressed table (packed `esi << 32 | slot`, linear probing,
golden-ratio spread), sized so all `L` slots fit below half load without
growth; duplicate idempotence, conflicting-duplicate rejection, and the
zero-alloc steady-state contract are unchanged (`tests/zero_alloc.rs` passes).

New `ingest` group in `benches/codec.rs`: pushes of `K - 1` distinct symbols
(no solve can trigger below `K`), construction excluded via `iter_batched`,
three arrival orders. Measured as three paired old/new runs pinned to one CPU
(`--quick`, criterion baselines); pair members are adjacent in time. Host
load drifted up to ±15% across the session (controls moved with it in both
directions), so deltas are taken within pairs; one window doubled *both*
builds' `in_order/56403` alike and is excluded as environment.

Worst-case medians per side, pair 1 (Core Ultra 7 258V):

| Case | sorted vec | open index | change |
| --- | ---: | ---: | ---: |
| ingest/in_order/1000 | 99.5 µs | 93.7 µs | −5% |
| ingest/interleaved/1000 | 124.0 µs | 93.7 µs | −24% |
| ingest/reversed/1000 | 139.8 µs | 93.1 µs | −33% |
| ingest/in_order/56403 | 5.99 ms | 5.86 ms | −2% |
| ingest/interleaved/56403 | 75.6 ms | 5.93 ms | −92% |
| ingest/reversed/56403 | 154.5 ms | 5.81 ms | −96% |

The ordered path keeps its speed (±2% at max `K`); every out-of-order shape
collapses onto it — arrival order no longer changes ingest cost. End-to-end
`decode/1000` is unmoved (+0.9%, inside noise): the solve dominates there,
and the removed penalty only mattered near max `K`. Controls (`prepare`,
`repair`) sit inside the session's drift band.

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

**This comparison table predates `gfm` scheduling rounds three through
five**, which cut consumer prepare at max `K` to ~0.45 s and `K = 1000`
decode to ~1.9 ms on this host (see `gfm`'s record); re-run the pinned
harness before quoting ratios from it.
