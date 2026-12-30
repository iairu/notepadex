//! Beyond Notepad++: View > Terminal, shells docked under the editor as in
//! Zed and VS Code, in tabs and in split panes. Each runs in a
//! pseudo-terminal (ConPTY on Windows), and vt100 keeps the screen its
//! output draws, colours, full-screen programs and scrollback included.
//! The web app has none of its own, but shows the one that somebody shares
//! with File > Collaborate (crate::collab).
//!
//! * [`desktop`]: the panel, its tabs, panes and commands
//! * [`view`]: one terminal: its text, keys, mouse, search and links
//! * [`paste`]: the question before pasted text that would run at once
//! * [`session`]: the program in the pseudo-terminal
//! * [`keep`]: shells go on while NotepadEX is started again
//! * [`screen`]: what it wrote: the text, the commands run, links, pictures
//! * [`integration`]: the scripts that make shells mark their commands
//! * [`saved`]: terminals come back with the session

#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod integration;
#[cfg(not(target_arch = "wasm32"))]
mod keep;
#[cfg(not(target_arch = "wasm32"))]
mod layout;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod links;
mod paste;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod pictures;
#[cfg(not(target_arch = "wasm32"))]
mod saved;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod screen;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod session;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod stream;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod view;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{
    close_if_empty, container_starting, on_exit, open_in, open_shared, poll_tasks, prefs_events,
    remote_argv, run, running_tasks, shell_choices, show, spawn_task, stop_task, stop_task_of,
    sync_prefs, task_process, task_screen, ui, Terminal, CONTAINER_STARTING,
};
#[cfg(test)]
pub use desktop::{
    has_shell, shells, shown_restricted, shown_shell, shown_size, shown_text, start_shell,
    task_text, try_shell, type_into, type_there, SHELL_COMBO,
};
#[cfg(not(target_arch = "wasm32"))]
pub use integration::dir as scripts;
#[cfg(not(target_arch = "wasm32"))]
pub use links::resolve as resolve_path;
#[cfg(not(target_arch = "wasm32"))]
pub use saved::frame as keep_noted;
#[cfg(not(target_arch = "wasm32"))]
pub use screen::{snapshot, Screen};
#[cfg(not(target_arch = "wasm32"))]
pub use session::sites::changed as sites_changed;
pub use session::{Session, Size};
pub use view::{Act, Pane, ZOOM};
#[cfg(target_arch = "wasm32")]
pub use web::{open_in, run, ui, Terminal};

pub const CMD_TERMINAL: i32 = 900_400;
pub const CMD_TERMINAL_NEW: i32 = 900_401;
pub const CMD_TERMINAL_RUN_SELECTION: i32 = 900_402;
pub const CMD_TERMINAL_HERE: i32 = 900_403;
/// A shell of the default WSL distro (Windows).
pub const CMD_TERMINAL_WSL: i32 = 900_404;
pub const CMD_TERMINAL_SPLIT_RIGHT: i32 = 900_405;
pub const CMD_TERMINAL_SPLIT_DOWN: i32 = 900_406;
pub const CMD_TERMINAL_FIND: i32 = 900_407;
pub const CMD_TERMINAL_CLOSE: i32 = 900_408;
/// A shell of the n-th WSL distro: `CMD_TERMINAL_WSL_DISTRO + n` (palette).
pub const CMD_TERMINAL_WSL_DISTRO: i32 = 900_410;
const MAX_DISTROS: i32 = 32;
pub const CMD_TERMINAL_PREV_COMMAND: i32 = 900_450;
pub const CMD_TERMINAL_NEXT_COMMAND: i32 = 900_451;
pub const CMD_TERMINAL_COPY_OUTPUT: i32 = 900_452;
pub const CMD_TERMINAL_FIRST: i32 = CMD_TERMINAL;
/// A new terminal with a shell from the list, whatever the default one.
pub const CMD_TERMINAL_CHOOSE: i32 = 900_453;
pub const CMD_TERMINAL_DEFAULT: i32 = 900_454;
pub const CMD_TERMINAL_LAST: i32 = CMD_TERMINAL_DEFAULT;

/// View > Terminal: its entries.
pub const MENU: &[(&str, i32)] = &[
    ("Show Terminal", CMD_TERMINAL),
    ("New Terminal", CMD_TERMINAL_NEW),
    ("New Terminal, Choose Shell...", CMD_TERMINAL_CHOOSE),
    ("Terminal in Document's Folder", CMD_TERMINAL_HERE),
    ("New WSL Terminal", CMD_TERMINAL_WSL),
    ("Split Terminal Right", CMD_TERMINAL_SPLIT_RIGHT),
    ("Split Terminal Down", CMD_TERMINAL_SPLIT_DOWN),
    ("Close Terminal", CMD_TERMINAL_CLOSE),
    ("Find in Terminal", CMD_TERMINAL_FIND),
    ("Previous Command", CMD_TERMINAL_PREV_COMMAND),
    ("Next Command", CMD_TERMINAL_NEXT_COMMAND),
    ("Copy Last Command Output", CMD_TERMINAL_COPY_OUTPUT),
    ("Run Selection in Terminal", CMD_TERMINAL_RUN_SELECTION),
    ("Choose Default Shell...", CMD_TERMINAL_DEFAULT),
];

pub fn handles(id: i32) -> bool {
    (CMD_TERMINAL_FIRST..=CMD_TERMINAL_LAST).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .map(|(t, id)| (format!("Terminal: {t}"), *id))
        .chain(distros::entries(distros::known()))
}

/// The WSL distros in the command palette.
///
/// `wsl.exe` can take seconds to list them, when Windows has to start WSL
/// first. So the start goes by the list of the last run, and another thread
/// asks for that of now.
pub mod distros {
    use super::{CMD_TERMINAL_WSL_DISTRO, MAX_DISTROS};

    /// The commands of `list`.
    pub fn entries(list: Vec<String>) -> impl Iterator<Item = (String, i32)> {
        (0..MAX_DISTROS).zip(list).map(|(i, d)| {
            let title = format!("Terminal: New WSL Terminal ({d})");
            (title, CMD_TERMINAL_WSL_DISTRO + i)
        })
    }

    #[cfg(not(windows))]
    pub fn known() -> Vec<String> {
        Vec::new()
    }

    #[cfg(windows)]
    pub use windows::{frame, known, look};

    #[cfg(windows)]
    mod windows {
        use super::*;
        use crate::app::App;
        use std::sync::Mutex;

        /// In this computer's settings folder: a name a line.
        const FILE: &str = "wsl-distros.txt";
        static KNOWN: Mutex<Option<Vec<String>>> = Mutex::new(None);
        /// They are others than in the last run.
        static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

        fn file() -> std::path::PathBuf {
            crate::app::local_config_dir().join(FILE)
        }

        /// As far as is known now.
        pub fn known() -> Vec<String> {
            let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
            known
                .get_or_insert_with(|| {
                    let text = std::fs::read_to_string(file()).unwrap_or_default();
                    text.lines().map(str::to_owned).collect()
                })
                .clone()
        }

        /// Asks which there are now.
        pub fn look(ctx: &egui::Context) {
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("WSL distros".into())
                .spawn(move || {
                    let now = nex_core::wsl::distros();
                    if now == known() {
                        return;
                    }
                    let _ = std::fs::write(file(), now.join("\n"));
                    *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
                    CHANGED.store(true, std::sync::atomic::Ordering::Release);
                    ctx.request_repaint();
                });
        }

        /// Every frame: takes others into the palette.
        pub fn frame(app: &mut App) {
            if CHANGED.swap(false, std::sync::atomic::Ordering::Acquire) {
                let range = CMD_TERMINAL_WSL_DISTRO..CMD_TERMINAL_WSL_DISTRO + MAX_DISTROS;
                app.palette.replace_commands(range, entries(known()));
            }
        }
    }
}

/// The id the terminal typed in has the keyboard focus under.
pub fn focus_id() -> egui::Id {
    egui::Id::unique("nex_terminal")
}

/// The same of the terminal somebody else shares.
pub fn shared_focus_id() -> egui::Id {
    egui::Id::unique("nex_shared_terminal")
}

/// The search field's.
fn find_id() -> egui::Id {
    egui::Id::unique("nex_terminal_find")
}

/// Whether the terminal has the keyboard: the editor's shortcuts then
/// leave the keys to the shell.
pub fn has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| {
        [focus_id(), find_id(), shared_focus_id()]
            .iter()
            .any(|id| m.has_focus(*id))
    })
}
