//! Real-time collaboration: several people edit the same open documents at
//! once and see each other's cursors, with no server to run.
//!
//! One person shares documents. Their NotepadEX is the *hub* ([`hub`]): it
//! listens for the others, who connect to it directly with the invitation
//! it makes ([`invite`]). The hub only orders and passes on what each
//! participant sends; the person who shares takes part in the session like
//! everyone else, over a channel instead of a connection.
//!
//! Texts converge because every participant holds each document as a CRDT,
//! the `text::Buffer` of the zedex editing core ([`shared`]). The document
//! in the editor stays an ordinary [`nex_core::Document`]: what changed in
//! it since the last frame goes into the CRDT, and what others changed in
//! the CRDT goes into the document. So saving, undo, reloading and every
//! editing command work on a shared document as on any other.
//!
//! Connections are encrypted and authenticated with the invitation's
//! secret ([`secure`]). A participant whose connection drops goes on
//! editing, and both sides exchange what they missed when it is back.

pub mod hub;
pub mod invite;
mod link;
pub mod reach;
pub mod secure;
mod session;
pub mod shared;
pub mod wire;

pub use invite::Invite;
pub use reach::Internet;
pub use session::{Event, Options, Person, Session, State};
pub use shared::Shared;

/// Called when something arrived, to have [`Session::poll`] called soon.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

/// The largest text that can be shared, in bytes.
pub const MAX_TEXT: usize = 32 << 20;
