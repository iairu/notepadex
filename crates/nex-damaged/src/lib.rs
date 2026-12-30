//! Tests that a damaged file cannot crash NotepadEX.
//!
//! Good sample files are damaged at random (bits flipped, pieces cut out,
//! repeated, nested or swapped, numbers made huge) and given to the readers.
//! A reader may refuse a file or read less of it. It may not panic, overflow
//! the stack, take gigabytes of memory or run for ever.
//!
//! The damage follows from a seed and a number, so a failure can be repeated.
//! `tests/readers.rs` has the readers of the library crates, and
//! `crates/notepadex/src/damaged.rs` those of the program itself.
//! docs/BUILDING.md says how to run them for longer, and how to let a fuzzer
//! (`fuzz.rs`) look for the damage instead.

mod damage;
#[cfg(nex_fuzz)]
mod fuzz;
mod memory;
mod run;

pub use damage::{damage, zip_parts, Parts, Rng};
pub use memory::Capped;
pub use run::{child, main, run, Reader};
