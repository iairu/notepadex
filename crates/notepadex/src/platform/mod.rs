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
/// Does `work` beside the window's own thread. The web app has only that one
/// and does it at once; `std::thread::spawn` would stop it there.
pub fn on_thread(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(work);
    #[cfg(target_arch = "wasm32")]
    work();
}

#[cfg(target_arch = "wasm32")]
pub mod parts;
#[cfg(target_arch = "wasm32")]
pub mod web_extensions;
#[cfg(target_arch = "wasm32")]
pub mod web_fs;
#[cfg(target_arch = "wasm32")]
pub mod web_settings;
#[cfg(target_arch = "wasm32")]
pub mod web_store;
#[cfg(target_arch = "wasm32")]
pub mod web_work;
