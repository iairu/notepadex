//! The engine of the log viewer, without its interface:
//!
//! - [`parse`] finds the level and the time stamp of a line, in the forms
//!   common loggers write them.
//! - [`tail`] reads a log file and follows it as it grows, through
//!   rotation (the file renamed or copied away and started again), and
//!   finds the older, rotated files of a log.
//! - [`rules`] are the filters and the highlight rules.
//! - [`model`] holds the lines of several logs merged by time, and which
//!   of them the filters show.

pub mod model;
pub mod parse;
pub mod rules;
pub mod tail;

pub use model::{LineId, Merged, Source};
pub use parse::{Level, Parser};
pub use rules::{Filter, Highlight, Pattern};
