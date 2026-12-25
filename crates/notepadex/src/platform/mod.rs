//! What differs between the desktop program and the web app: file dialogs,
//! saving, the clock and the stored session.
//!
//! Both sides offer the same functions, so the rest of the program does not
//! ask which one it runs on.

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::*;
#[cfg(target_arch = "wasm32")]
pub mod web_extensions;
#[cfg(target_arch = "wasm32")]
pub mod web_fs;
#[cfg(target_arch = "wasm32")]
pub mod web_settings;
#[cfg(target_arch = "wasm32")]
pub mod web_store;
