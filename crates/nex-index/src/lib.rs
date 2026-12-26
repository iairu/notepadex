//! The search index of Find in Files.
//!
//! Of every text file it keeps a [`Signature`]: which sequences of three
//! characters are in it, a few kilobytes for a source file. A search works
//! out which sequences a match cannot do without ([`Need`]); a file whose
//! signature lacks one of them is not opened. The index only ever rules
//! files out. A file it knows nothing of, or that is not the size and age
//! it was when it was indexed ([`Stamp`]), is read, so the results are
//! those of a search without an index.

mod fold;
mod folder;
mod need;
mod signature;

pub use fold::fold;
pub use folder::{Entry, Folder, Stamp, Verdict};
pub use need::Need;
pub use signature::{Maker, Signature};
