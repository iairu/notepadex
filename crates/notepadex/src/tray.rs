//! The icon in the system tray (the notification area).
//!
//! As in Notepad++ (`NppBigSwitch.cpp`, `WM_SYSCOMMAND` and
//! `NPPM_INTERNAL_MINIMIZED_TRAY`): Preferences > MISC. > "… system tray"
//! sends the window to the tray when it is minimized, closed, or both. The
//! icon is there only while the window is hidden, unless NotepadEX was
//! started with `-systemtray`, which keeps it for good and turns Close into
//! Minimize. A left click on the icon brings the window back, a middle click
//! is New and Paste, and a right click opens `IDR_SYSTRAYPOPUP_MENU`.

use crate::app::App;
use crate::resources::cmd::*;
use egui::{Context, ViewportCommand};

/// Preferences > MISC. > `IDC_COMBO_SYSTRAY_ACTION_CHOICE`, in the order of
/// its list ("No action on", "Minimize to", "Close to", "Minimize / Close to").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    None,
    Minimize,
    Close,
    MinimizeClose,
}

impl Action {
    pub fn from_choice(choice: usize) -> Action {
        match choice {
            1 => Action::Minimize,
            2 => Action::Close,
            3 => Action::MinimizeClose,
            _ => Action::None,
        }
    }

    pub fn on_minimize(self) -> bool {
        matches!(self, Action::Minimize | Action::MinimizeClose)
    }

    pub fn on_close(self) -> bool {
        matches!(self, Action::Close | Action::MinimizeClose)
    }
}

/// The choice of Preferences > MISC.
pub fn action(app: &App) -> Action {
    let page = app.dialogs.preference_page("MISC.");
    Action::from_choice(crate::prefs::choice(
        page,
        "IDC_COMBO_SYSTRAY_ACTION_CHOICE",
    ))
}

#[derive(Default)]
pub struct Tray {
    /// `-systemtray`: started in the tray. The icon stays after the window
    /// comes back, and closing the window only hides it again.
    pub prelaunch: bool,
    /// The window is hidden; only the icon shows.
    pub hidden: bool,
    /// File > Exit: this close quits, whatever the preference says.
    pub quitting: bool,
    started: bool,
    #[cfg(not(target_arch = "wasm32"))]
    icon: Option<native::Icon>,
}

/// The window's Minimize button or the system's minimize. True when the
/// window went to the tray instead.
pub fn minimize(app: &mut App, ctx: &Context) -> bool {
    if crate::platform::IS_WEB || !(app.tray.prelaunch || action(app).on_minimize()) {
        return false;
    }
    hide(app, ctx);
    true
}

/// The window is asked to close (its Close button, Alt+F4). True when it
/// went to the tray instead; the close is then cancelled.
pub fn intercept_close(app: &mut App, ctx: &Context) -> bool {
    let quitting = std::mem::take(&mut app.tray.quitting);
    // git waits for this window to close
    if crate::platform::IS_WEB
        || app.is_exiting()
        || app.merge.waited_for
        || crate::update::leaving(app)
    {
        return false;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if crate::safe_start::leaving(app) {
        return false;
    }
    // with -systemtray even File > Exit only hides the window (WM_CLOSE
    // becomes SC_MINIMIZE there)
    let to_tray = app.tray.prelaunch || (!quitting && action(app).on_close());
    if !to_tray {
        return false;
    }
    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
    hide(app, ctx);
    true
}

/// Sets whether closing the window leaves NotepadEX in the tray (Quick Note
/// Settings), in Preferences > MISC.; what minimizing does stays.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn set_on_close(app: &mut App, stays: bool) {
    let now = action(app);
    if now.on_close() == stays {
        return;
    }
    let choice = match (now.on_minimize(), stays) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
    };
    let page = app.dialogs.preference_page_mut("MISC.");
    let id = "IDC_COMBO_SYSTRAY_ACTION_CHOICE".to_string();
    page.selected.insert(id, choice);
}

/// Hides the window and shows the icon.
fn hide(app: &mut App, ctx: &Context) {
    if !show_icon(app, ctx) {
        // without an icon the window could not come back: minimize it
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        return;
    }
    app.tray.hidden = true;
    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
}

/// Brings the window back from the tray (Activate, a click on the icon).
pub fn restore(app: &mut App, ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    if app.tray.hidden {
        app.tray.hidden = false;
        if !app.tray.prelaunch {
            remove_icon(app);
        }
    }
}

/// Close Tray Icon: the icon goes, and a hidden window quits (asking about
/// unsaved documents, so it is shown first).
pub fn close_icon(app: &mut App, ctx: &Context) {
    app.tray.prelaunch = false;
    remove_icon(app);
    if app.tray.hidden {
        restore(app, ctx);
        app.tray.quitting = true;
        if app.is_locked() {
            // (it runs no commands)
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        app.pending_commands.push(IDM_FILE_EXIT);
    }
}

/// Called every pass, also while the window is hidden (`App::logic`):
/// starts `-systemtray` in the tray, sends a minimized window there and
/// runs what was clicked on the icon.
pub fn poll(app: &mut App, ctx: &Context) {
    if crate::platform::IS_WEB {
        return;
    }
    if !app.tray.started {
        app.tray.started = true;
        if app.tray.prelaunch {
            hide(app, ctx);
        }
    }
    if !app.tray.hidden {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if minimized && (app.tray.prelaunch || action(app).on_minimize()) {
            hide(app, ctx);
        }
    }
    for id in take_commands() {
        match id {
            IDM_SYSTRAYPOPUP_CLOSE => close_icon(app, ctx),
            IDM_SYSTRAYPOPUP_ACTIVATE => restore(app, ctx),
            #[cfg(not(target_arch = "wasm32"))]
            crate::away::CMD_LOCK if !app.is_locked() => {
                if !crate::vault::entered() {
                    // it asks for a password first
                    restore(app, ctx);
                }
                crate::away::run(app, ctx);
            }
            // the window that asks for the password; nothing is done behind it
            _ if app.is_locked() => restore(app, ctx),
            // a window of its own: this one stays where it is
            #[cfg(not(target_arch = "wasm32"))]
            crate::quick_note::CMD_QUICK_NOTE => crate::quick_note::open(app, ctx),
            id => {
                // the window has to be there to run the command
                restore(app, ctx);
                app.pending_commands.push(id);
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn show_icon(app: &mut App, ctx: &Context) -> bool {
    if app.tray.icon.is_none() {
        app.tray.icon = native::Icon::new(ctx);
    }
    app.tray.icon.is_some()
}

#[cfg(target_arch = "wasm32")]
fn show_icon(_app: &mut App, _ctx: &Context) -> bool {
    false
}

/// The window closes: its icon goes too.
#[cfg(not(target_arch = "wasm32"))]
pub fn leave(app: &mut App) {
    remove_icon(app);
}

fn remove_icon(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.tray.icon = None;
    }
    let _ = app;
}

#[cfg(not(target_arch = "wasm32"))]
fn take_commands() -> Vec<i32> {
    std::mem::take(&mut *native::queue())
}

#[cfg(target_arch = "wasm32")]
fn take_commands() -> Vec<i32> {
    Vec::new()
}

/// The menu of the icon: `IDR_SYSTRAYPOPUP_MENU`'s one popup, as
/// (label, command) pairs; None is a separator.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn menu_items() -> Vec<Option<(String, i32)>> {
    use nex_rc::MenuItem;
    fn walk(items: &[MenuItem], out: &mut Vec<Option<(String, i32)>>) {
        for item in items {
            match item {
                MenuItem::Separator => out.push(None),
                MenuItem::Item { text, id, .. } => {
                    let text = crate::native_lang::command(*id, text).into_owned();
                    out.push(Some((text, *id)))
                }
                MenuItem::Popup { items, .. } => walk(items, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &crate::resources::menu("IDR_SYSTRAYPOPUP_MENU").items,
        &mut out,
    );
    // beyond Notepad++: before the separator over Close Tray Icon
    #[cfg(not(target_arch = "wasm32"))]
    {
        let end = out.iter().rposition(Option::is_none).unwrap_or(out.len());
        for (title, id) in [
            (crate::away::TITLE, crate::away::CMD_LOCK),
            ("Quick Note", crate::quick_note::CMD_QUICK_NOTE),
        ] {
            out.insert(end, Some((title.to_string(), id)));
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::sync::{Mutex, MutexGuard, Once};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    static QUEUE: Mutex<Vec<i32>> = Mutex::new(Vec::new());

    /// What was clicked on the icon or its menu, not yet run.
    pub fn queue() -> MutexGuard<'static, Vec<i32>> {
        QUEUE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(ctx: &Context, id: i32) {
        queue().push(id);
        ctx.request_repaint();
    }

    /// The icon in the tray; dropping it removes it.
    pub struct Icon {
        _icon: TrayIcon,
    }

    impl Icon {
        pub fn new(ctx: &Context) -> Option<Icon> {
            static HANDLERS: Once = Once::new();
            HANDLERS.call_once(|| {
                let c = ctx.clone();
                TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                    if let TrayIconEvent::Click {
                        button,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        match button {
                            MouseButton::Left => push(&c, IDM_SYSTRAYPOPUP_ACTIVATE),
                            MouseButton::Middle => push(&c, IDM_SYSTRAYPOPUP_NEW_AND_PASTE),
                            MouseButton::Right => {}
                        }
                    }
                }));
                let c = ctx.clone();
                MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                    if let Ok(id) = event.id.0.parse::<i32>() {
                        push(&c, id);
                    }
                })));
            });

            let menu = Menu::new();
            for item in menu_items() {
                let _ = match item {
                    None => menu.append(&PredefinedMenuItem::separator()),
                    Some((text, id)) => {
                        menu.append(&MenuItem::with_id(id.to_string(), text, true, None))
                    }
                };
            }
            let rgba = crate::app::load_icon(
                include_bytes!("../../../docs/brand/logo/notepadex.ico"),
                32,
            )?;
            let icon =
                tray_icon::Icon::from_rgba(rgba.to_vec(), rgba.width(), rgba.height()).ok()?;
            let tray = TrayIconBuilder::new()
                .with_id("notepadex")
                .with_icon(icon)
                .with_tooltip("NotepadEX")
                .with_title("NotepadEX")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .ok()?;
            Some(Icon { _icon: tray })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preference_choices() {
        assert_eq!(Action::from_choice(0), Action::None);
        assert!(!Action::None.on_minimize() && !Action::None.on_close());
        assert!(Action::from_choice(1).on_minimize() && !Action::from_choice(1).on_close());
        assert!(!Action::from_choice(2).on_minimize() && Action::from_choice(2).on_close());
        assert!(Action::from_choice(3).on_minimize() && Action::from_choice(3).on_close());
    }

    #[test]
    fn the_menu_is_notepad_plus_plus_tray_menu() {
        let items = menu_items();
        let labels: Vec<&str> = items
            .iter()
            .map(|i| i.as_ref().map_or("-", |(t, _)| t.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                "Activate",
                "-",
                "New",
                "New and Paste",
                "Open...",
                "Find in Files...",
                "Quick Note",
                "Lock NotepadEX",
                "-",
                "Close Tray Icon"
            ]
        );
        assert_eq!(items[0].as_ref().unwrap().1, IDM_SYSTRAYPOPUP_ACTIVATE);
        assert_eq!(items[5].as_ref().unwrap().1, IDM_SEARCH_FINDINFILES);
    }
}
