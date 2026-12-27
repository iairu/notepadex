//! Real-time collaboration: several people edit the same open documents at
//! once and see each other's cursors.
//!
//! One person shares documents. Their NotepadEX is the *hub* ([`hub`]): it
//! listens for the others, who connect to it directly with the invitation
//! it makes ([`invite`]). The hub only orders and passes on what each
//! participant sends; the person who shares takes part in the session like
//! everyone else, over a channel instead of a connection.
//!
//! Those who cannot connect directly meet the hub at a relay
//! ([`relay`], crate nex-relay), which passes on what it cannot read. It
//! is the only way for the web app, both to join and to share.
//!
//! Texts converge because every participant holds each document as a CRDT,
//! the `text::Buffer` of the zedex editing core ([`shared`]). The document
//! in the editor stays an ordinary [`nex_core::Document`]: what changed in
//! it since the last frame goes into the CRDT, and what others changed in
//! the CRDT goes into the document. So saving, undo, reloading and every
//! editing command work on a shared document as on any other.
//!
//! A whole folder can be shared too ([`project`]): the others see the
//! names of its files and ask the one who shares to open, search and save
//! them, and to make, rename and delete files and folders. Nothing but that
//! computer ever touches the folder, and it checks what it is asked for.
//!
//! The one who shares can share a terminal, too: what it writes goes to
//! those who watch it, and what they type comes back while the one who
//! shares lets them. The hub drops what is typed otherwise.
//!
//! Those in a session can talk to each other: the hub passes voices on,
//! which go past the interface ([`VoiceLine`]) to be on time. They can show
//! each other a screen, too: the hub keeps it as it is now, and everybody
//! who looks at it gets what changed as fast as their connection takes it
//! ([`Pace`]).
//!
//! A channel ([`channel`]) is a session without an end: whoever of its
//! members comes first is the hub, and when they leave, another one is.
//!
//! Each member of a channel has a key of their own ([`members`]), so that
//! somebody new has to be let in, and one can be sent away.
//!
//! Connections are encrypted and authenticated with the invitation's
//! secret ([`secure`]). A participant whose connection drops goes on
//! editing, and both sides exchange what they missed when it is back.

#[cfg(not(target_arch = "wasm32"))]
pub mod channel;
pub mod hub;
pub mod invite;
#[cfg(not(target_arch = "wasm32"))]
mod link;
pub mod members;
mod pace;
pub mod project;
#[cfg(not(target_arch = "wasm32"))]
pub mod reach;
#[cfg(not(target_arch = "wasm32"))]
pub mod relay;
#[cfg(target_arch = "wasm32")]
#[path = "relay_web.rs"]
pub mod relay;
pub mod secure;
mod session;
pub mod shared;
pub mod wire;

pub use invite::{Invite, Meeting, Relay};
pub use pace::Pace;
pub use session::{Cue, Event, Options, Person, Session, State, VoiceLine};
pub use shared::Shared;

use std::net::SocketAddr;

/// Where people on the internet can join.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Internet {
    /// Not asked for.
    #[default]
    Off,
    /// The router is being asked.
    Asking,
    /// The router passes this address on to the hub.
    Open(SocketAddr),
    /// It does not, and why.
    Closed(String),
}

/// Whether people can join through the relay.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Through {
    /// There is none.
    #[default]
    Off,
    Asking,
    Open,
    /// The relay cannot be used at the moment, and why; it is tried again.
    Closed(String),
}

/// Called when something arrived, to have [`Session::poll`] called soon.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

/// The largest text that can be shared, in bytes.
pub const MAX_TEXT: usize = 32 << 20;
