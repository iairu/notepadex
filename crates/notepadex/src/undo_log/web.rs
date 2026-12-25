//! The web app keeps nothing of a replacement when its page is closed.

use crate::note_links::Move;
use crate::replace_files::Undo;
use std::path::Path;

#[allow(dead_code)]
pub struct Head {
    pub time: u64,
    pub needle: String,
    pub moves: Vec<Move>,
    pub structural: bool,
}

pub struct Log;

impl Log {
    pub fn new(_: Head, _: bool) -> Log {
        Log
    }

    pub fn number(&self) -> u64 {
        0
    }

    pub fn add(&self, _: &Undo) {}

    pub fn flush(&self) {}

    pub fn not_changed(&self, _: u64) {}

    pub fn left(&self, _: Vec<u64>) {}

    pub fn moved(&self, _: &Path, _: &Path) {}

    pub fn done(&self) -> Option<String> {
        None
    }

    pub fn remove(&self) {}
}
