//! Consolidated tests covering the `internals` facade (frozen tables,
//! parameter lookup, `Rand`/`Deg`/`Tuple`/`Enc`, and constraint rows).

#[path = "../fixtures/mod.rs"]
mod fixtures;

mod constraints;
mod generators;
mod parameters;
mod tables;
