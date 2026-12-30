//! The process that all windows share (crate nex-share): it runs the
//! language servers (nex-lsp's `share`), keeps the search index
//! ([`crate::search_index`]) and watches folders ([`crate::disk_watch`]).
//! Each window is a process of its own, and would do all of that once more
//! for the same project.
//!
//! It is another NotepadEX, started when a window first needs it, and ends
//! with the last one. `"share_between_windows": false` in settings.json has
//! each window do its own work.

use nex_share::{Place, Service, Starter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const SERVICES: &[(&str, Service)] = &[
    (nex_lsp::share::SERVICE, nex_lsp::share::serve),
    (crate::search_index::SERVICE, crate::search_index::serve),
    (
        crate::search_index::SEARCH,
        crate::search_index::serve_search,
    ),
    (crate::disk_watch::SERVICE, crate::disk_watch::serve),
];

static HOST: AtomicBool = AtomicBool::new(false);

/// Whether this is that process. It does all itself.
pub fn is_host() -> bool {
    HOST.load(Ordering::Relaxed)
}

#[cfg(test)]
pub fn become_host() {
    HOST.store(true, Ordering::Relaxed);
}

/// Runs as that process when this one was started as it; the exit code.
pub fn run_if_asked() -> Option<i32> {
    if std::env::args_os().nth(1)? != nex_share::ARGUMENT {
        return None;
    }
    HOST.store(true, Ordering::Relaxed);
    nex_share::run_if_asked(SERVICES)
}

fn dir() -> PathBuf {
    crate::app::local_config_dir().join("shared")
}

/// Before anything that uses it.
pub fn start() {
    if !crate::settings_json::share_between_windows() {
        return;
    }
    // (an AppImage is mounted by whoever runs it, so the file is started)
    let Ok(program) = crate::appimage::program() else {
        return;
    };
    nex_share::configure(Some(Place {
        dir: dir(),
        version: version(&program),
        starter: Starter {
            program,
            args: vec![nex_share::ARGUMENT.into()],
        },
    }));
}

/// Windows of one program share a process: another version may not know what
/// this one asks for.
fn version(program: &Path) -> String {
    use sha2::Digest as _;
    let meta = std::fs::metadata(program).ok();
    let made = meta.as_ref().map(|m| (m.len(), m.modified().ok()));
    let all = format!(
        "{} {} {made:?}",
        env!("CARGO_PKG_VERSION"),
        program.display()
    );
    nex_share::meet::hex(&sha2::Sha256::digest(all)[..8])
}

/// The program is about to be replaced: waits a moment for the process to
/// end, as Windows does not replace one that runs.
pub fn wait_until_gone() {
    nex_share::wait_until_gone(&dir(), std::time::Duration::from_secs(15));
}
