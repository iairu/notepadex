//! The host of a terminal on Windows (crate nex_terminal). It is copied
//! into the settings folder and runs there, so the installed one can be
//! replaced while terminals run.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    // (portable-pty looks for a conpty.dll by its name)
    nex_foreign::only_from_windows();
    // it also starts the programs in the fence
    nex_fence::run_if_asked();
    std::process::exit(nex_terminal::host::run_if_asked().unwrap_or(2));
}
