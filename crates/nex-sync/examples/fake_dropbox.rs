//! A Dropbox app folder in memory, served over HTTP on 127.0.0.1, to try
//! the applications against without an account:
//!
//! ```text
//! cargo run -p nex-sync --example fake_dropbox -- 48999
//! NOTEPADEX_DROPBOX_TEST_SERVER=http://127.0.0.1:48999 NOTEPADEX_DROPBOX_APP_KEY=app-key notepadex
//! ```
//!
//! (Debug builds of the desktop host only.) The code to link with is
//! `CODE`; the access token `access0` is valid from the start.

#[path = "../tests/common/mod.rs"]
mod common;

use std::net::TcpListener;

fn main() -> std::io::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(48999);
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("fake Dropbox on http://127.0.0.1:{port}");
    common::server::serve(listener, true);
    Ok(())
}
