> [!WARNING]
> This library was made with the help of AI. While the library has tests
> to check for regressions, things may break. Audit the code yourself, or
> with your own agent before using.

# raptor-q

**raptor-q** is a safe Rust implementation of the RaptorQ fully-specified
FEC scheme for object delivery, [RFC 6330](https://www.rfc-editor.org/rfc/rfc6330)
(FEC Encoding ID 6), including verified
[erratum 5548](https://www.rfc-editor.org/errata/eid5548) on the
transfer-length bound.

It covers the whole scheme:

- the 12-octet Object Transmission Information and 4-octet FEC Payload
  IDs, in network byte order;
- object → source-block → sub-block partitioning, sub-block-symbol
  gathering, coding padding, and exact `F`-octet reassembly;
- every supported `K` in `1..=56403` through the frozen Table 2 rows;
- bit-exact `Rand`, `Deg`, `Tuple`, and `Enc` construction, LDPC and HDPC
  pre-coding (the HDPC product `MT·GAMMA` is generated in
  `O(H·(K'+S))`, never materialized), and ESI↔ISI translation;
- systematic source symbols and unbounded repair generation within the
  24-bit ESI domain;
- decoding of every mathematically sufficient received set: rank
  deficiency is *status* (`NeedMoreSymbols`), extra equations are
  retained, duplicate ESIs dedupe, conflicting duplicates and
  inconsistent systems are typed errors.

Field arithmetic is `fgf`'s `Gf8D` — GF(256) under polynomial `0x11D`,
generator `2`, exactly the RFC §5.7 octet field, with runtime-dispatched
SIMD kernels. Inactivation decoding is `gfm::Hybrid`, fed the RFC's
permanently-inactive columns up front. This crate contains no `unsafe`
code, no private field loop, and no second Gaussian elimination.

Steady-state repair generation, duplicate ingest, re-solves, and recovery
replay perform **no heap allocation** — counted with a global allocator
in `tests/zero_alloc.rs`, not asserted.

> FEC provides erasure protection only. It does not authenticate data: a
> corrupted or malicious encoding symbol contaminates the recovered
> object. Verify integrity out of band.

## Usage

Encode a source block, lose symbols, and recover from repairs:

```rust
use raptor_q::{DecodeStatus, EncodingSymbolId, SourceBlockDecoder, SourceBlockEncoder};

let source: Vec<u8> = bytes_of_a_block(); // exactly K * T octets
let k = (source.len() / t) as u32;

let mut encoder = SourceBlockEncoder::new(k, t, &source)?;
let mut decoder = SourceBlockDecoder::new(k, t)?;

let mut symbol = vec![0u8; t];
let mut esi = k;
while !decoder.is_complete() {
    encoder.encode_into(EncodingSymbolId::new(esi)?, &mut symbol)?;
    decoder.push(EncodingSymbolId::new(esi)?, &symbol)?; // may need more
    esi += 1;
}
assert_eq!(decoder.source_block(), Some(&source[..]));
```

Whole objects go through `Oti` (parse/serialize the 12-octet OTI),
`Geometry` (partitioning), `ObjectEncoder`, and `ObjectDecoder`;
`PayloadId` and `Packet` cover the 4-octet packet header and multi-symbol
packet bodies. `derive_oti` implements the RFC §4.3 recommended
derivation of `T`, `Z`, `N` from working-memory constraints.

The frozen RFC tables are exported under the `internals` feature, guarded
by a fingerprint test; nothing there is a compatibility promise.

## Features

- `std` (default) — runtime CPU detection through `fgf`/`gfm`.
- `simd` (default, implies `std`) — runtime-dispatched SIMD kernels.
- `internals` — the frozen tables and unstable row streams, for
  benchmarks and experimentation.

## Build

```sh
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
```

The numeric tables in `src/tables.rs` are verbatim code components of
RFC 6330 and carry the IETF Trust's Simplified BSD License notice in
that file; the rest of the crate is MIT.

## MSRV

Rust 1.89 (edition 2024).

## License

MIT — see [LICENSE](LICENSE), plus the IETF Trust notice covering the
extracted RFC tables noted above.
