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

## Object layer: no scratch hops, hoisted sub-block offsets

The encoder gathered every symbol object → scratch → slab (two hops per
symbol) and decoder reassembly mirrored it; both re-summed the sub-block
prefix offsets per sub-block per symbol — O(N²) per block. Offsets are now
hoisted once per construction, and with `N = 1`, where symbols are
contiguous inside the object, the encoder copies each symbol straight into
its slab slot while reassembly collapses to one clipped copy per block. A
whole-block `memcpy` variant was measured first and rejected: **+19%** on
this host (fresh-page faults interleave badly with the large-copy path);
per-symbol direct copies won instead.

New `object` group (encode: F = 3.61 MB single max-`K` block, T = 64;
reassembly: F = 98 KiB, T = 1024, completed decoder built in excluded
setup). Paired criterion medians:

| Case | before | after | change |
| --- | ---: | ---: | ---: |
| encode_setup N=1 | 2.272 ms | 2.146 ms | −5.5% |
| encode_setup N=16 | 5.318 ms | 3.827 ms | −28% |
| reassembly N=1 | 12.30 µs | 10.52 µs | −14% |
| reassembly N=16 | 15.01 µs | 14.80 µs | −1.4% (noise) |

The N=16 win is the offset hoist; N=1's is the removed scratch hop (the
compiler had not fused the old round-trip). Block-codec controls were flat.

## Decoder completion: copy received source symbols

Full-rank completion regenerated every source symbol through its `Enc`
support. A received source symbol is a retained equation of the solved
consistent system, so its accepted bytes equal its regeneration; those
slots now copy from the ingest slab, skipping the tuple derivation and the
support XOR chain for ~95% of symbols at low loss. `try_decode`
re-verification is untouched (it lives in the solver's consistency check);
the mixed-loss round-trip tests still assert exact recovery. Three paired
old/new runs, adjacent in time:

| Case | before | after | paired deltas |
| --- | ---: | ---: | --- |
| decode/10 | 23.7 µs | 23.7 µs | flat |
| decode/100 | 150.5 µs | 145.6 µs | −3.4% |
| decode/1000 | 2.184 ms | 2.108 ms | −3.6%, −5.1%, −1.8% |
| decode/56403 | 522.6 ms | ~520 ms | −0.9%, −1.8% |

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

Refreshed 2026-08-26 with everything landed: the open-addressed ESI index,
HDPC rows without sorting, the object-layer copy cuts, and completion
copying, on top of `gfm` scheduling rounds one through five. Reference
pinned at `83cf194` (v2.0.1, Apache-2.0); same host (Intel Core Ultra 7
258V), release profile, pinned CPU, one harness binary, max of three timed
runs per number, `T = 64`, single source block. Decode keeps 95% of source
symbols and repairs to completion; each library's minimal repair count is
probed untimed (both settled on the same counts: 5, 50, 2820), and each
decodes its own packets to the exact source bytes (asserted by the harness).
Their repair throughput is one `repair_packets(i, 1)` call per symbol —
including its per-call `Vec`/packet construction — against our one
`encode_into` into a caller buffer, so the repair rows are not directly
comparable with the pre-refresh table's methodology.

| Metric | K | `raptor-q` | `raptorq` | Ratio |
| --- | --- | --- | --- | --- |
| prepare | 100 | 0.247 ms | 0.192 ms | 1.28x slower |
| prepare | 1000 | 2.312 ms | 1.506 ms | 1.54x slower |
| prepare | 56403 | 527.7 ms | 149.1 ms | 3.54x slower |
| repair/symbol | 100 | 99.3 ns | 83.4 ns | 1.19x slower |
| repair/symbol | 56403 | 334.8 ns | 788.0 ns | 2.36x faster |
| decode | 100 | 0.175 ms | 0.126 ms | 1.39x slower |
| decode | 1000 | 2.513 ms | 1.249 ms | 2.01x slower |
| decode | 56403 | 527.3 ms | 127.2 ms | 4.15x slower |

Movement since the previous record (taken after `gfm`'s second scheduling
round): prepare at max `K` 12x → 3.5x, decode at max `K` 11x → 4.2x,
`K = 1000` decode 3.1x → 2.0x, small-`K` prepare 1.9x → 1.3x. Repair bytes
are untouched by this session's optimizations (frozen fingerprints green),
so the byte-identity and cross-decode results from the previous record
carry over: at this pin, repair symbols were verified **byte-identical**
at identical ESIs for `K` = 100, 1000, and 56403, and each library decoded
the other's repair packets to the exact source block — the frozen-oracle
guarantee upgraded to agreement with a second, independent, production
implementation.

Where the remaining gap lives: the max-`K` prepare/decode cost is inside
`gfm`'s solve — sparse-loop merges, deferred release, and the dense phase
(see `gfm`'s `BENCHMARKS.md`; their `pi_solver` runs packed 64-column-word
binary elimination against `gfm`'s byte matrices with 32-byte pitch). At
small `K` the reference's cached encoding plans beat per-symbol tuple
derivation, and its one-shot decode call has no per-push solve-attempt
policy. Steady-state repair generation at max `K` leads 2.4x.
