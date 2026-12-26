//! Code of other programs stays out of NotepadEX on Windows (crate
//! nex_foreign): libraries that lie in the folder of a document or in
//! `PATH`, and those that another program hooks into every window
//! (Preferences > MISC. > Block code of other programs).
//!
//! Notepad++ plugins are the exception. One in a process of its own finds
//! its libraries as in Notepad++, except in the current folder. One inside
//! NotepadEX is loaded with those that lie beside it (npp::win::Loaded).

use crate::app::App;
use crate::dialog::DialogEvents;
use nex_foreign::Hooks;
use std::sync::OnceLock;

pub const SETTING: &str = "IDC_CHECK_BLOCKFOREIGN";
const PAGE: &str = "MISC.";

/// What became of the hooks at this start. None: the user turned it off.
static HOOKS: OnceLock<Option<Hooks>> = OnceLock::new();

/// First thing in `main`, for every process that this program is started
/// as.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn begin() {
    #[cfg(windows)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == crate::npp::PLUGIN_ARGUMENT)
    {
        nex_foreign::not_from_current_folder();
        return;
    }
    nex_foreign::only_from_windows();
}

fn wanted(stored: &crate::config::Values) -> bool {
    stored
        .get(&format!("Preferences/{PAGE}/Check/{SETTING}"))
        .is_none_or(|v| crate::config::is_true(v))
}

/// Before there is a window.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn hooks(stored: &crate::config::Values) {
    HOOKS.get_or_init(|| wanted(stored).then(nex_foreign::refuse_hooks));
}

pub fn page_events(app: &mut App, events: &DialogEvents) {
    if events.changed.as_deref() != Some(SETTING) {
        return;
    }
    // Windows does not take it back for a process that runs
    app.dialogs.message(
        "Block code of other programs",
        "This takes effect when NotepadEX starts the next time.",
    );
}

/// For ? > Debug Info.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn debug_info() -> &'static str {
    match HOOKS.get() {
        Some(Some(Hooks::Refused)) => "blocked",
        Some(Some(Hooks::ScreenReader)) => "hooks allowed, for the screen reader",
        Some(Some(Hooks::InputMethod)) => "hooks allowed, for an old input method",
        Some(Some(Hooks::Failed)) => "hooks allowed, Windows cannot block them",
        Some(None) => "hooks allowed, turned off in Preferences",
        None => "hooks allowed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_are_refused_unless_the_user_allows_them() {
        let key = format!("Preferences/{PAGE}/Check/{SETTING}");
        let mut stored = crate::config::Values::default();
        assert!(wanted(&stored));
        stored.insert(key.clone(), "yes".into());
        assert!(wanted(&stored));
        stored.insert(key, "no".into());
        assert!(!wanted(&stored));
    }
}
