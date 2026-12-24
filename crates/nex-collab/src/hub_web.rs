//! The hub (hub.rs) in the web app: a browser page joins sessions, but
//! shares none, so there never is one.

use crate::secure::Secret;
use crate::wire::*;

#[allow(dead_code)]
pub enum Control {
    Share(DocState, Option<String>),
    Locate(DocId, String),
    Project(Option<ProjectInfo>),
    Answer(PersonId, u32, Answer),
    Unshare(DocId),
    Remove(PersonId),
    Message(ToHub),
    Mark(DocId),
    End(&'static str),
}

pub enum Hub {}

impl Hub {
    pub fn port(&self) -> u16 {
        match *self {}
    }

    pub fn secret(&self) -> Secret {
        match *self {}
    }

    pub fn new_secret(&self) {
        match *self {}
    }

    pub fn control(&self, _: Control) {
        match *self {}
    }
}
