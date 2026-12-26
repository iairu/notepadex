//! Where a program spends its time.
//!
//! [`Recording`] starts a program, or everything a command starts, so that
//! it is looked at some hundred times a second:
//!
//! * JavaScript, Python, Ruby and Java are recorded from the inside, by
//!   scripts of ours or by the profiler their runtime has. Only variables
//!   of the environment ask for it, so whatever a command starts (npm, a
//!   test runner, workers) is recorded too.
//! * Compiled programs are recorded from the outside: by `perf` on Linux,
//!   by `sample` on macOS and by [`windows`] on Windows.
//!
//! [`read`] reads what they write, and the files of other profilers. The
//! result is a [`Profile`]: the functions, who called whom, and the time
//! of each line.
//!
//! [`stack`] looks at a thread of the program itself, one that hangs, and
//! [`names`] knows the functions of a program without debug information.

pub mod names;
mod native;
mod own;
mod paths;
pub mod profile;
pub mod read;
mod record;
mod sourcemap;
pub mod stack;

pub use profile::{Clock, Func, LineTime, Lines, Node, Profile, Raw, Tree};
pub use read::open;
pub use record::{is_inside, Missing, Recording};
