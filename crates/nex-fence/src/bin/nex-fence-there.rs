//! Runs a project's code inside the fence on a server, in a WSL distro or
//! in a dev container: NotepadEX copies it there (nex_fence::there).

fn main() {
    #[cfg(target_os = "linux")]
    nex_fence::there_main();
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("This runs on Linux only.");
        std::process::exit(126);
    }
}
