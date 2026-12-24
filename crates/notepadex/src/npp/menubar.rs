//! Notepad++'s menu bar and its commands as plugins meet them.
//!
//! NotepadEX draws its menus itself. A plugin that asks for the menu
//! (`NPPM_GETMENUHANDLE`, `NPPM_INTERNAL_GETMENU`) gets a real one with the
//! same entries: it looks up check marks and shortcuts in it. And a plugin
//! that took over the messages of the main window (HexEditor does) sees the
//! commands as `WM_COMMAND`, wherever they were chosen, and may answer them
//! itself.

use super::win::{self, call, with_app, HMENU};
use super::{host, place};
use crate::app::App;
use crate::resources::cmd;
use nex_rc::MenuItem;
use std::cell::Cell;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_F1, VK_F24, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Notepad++'s menu bar for plugins.
#[derive(Default)]
pub struct MenuBar {
    /// The text of every entry with a command, without its shortcut, and
    /// the shortcut it was last shown with.
    entries: HashMap<i32, (String, Option<String>)>,
}

/// The menu bar, once it is asked for: `NPPM_GETMENUHANDLE` answers with it
/// as it is now.
pub fn main_menu(app: &mut App) -> HMENU {
    let Some(h) = app.npp.host.as_mut() else {
        return std::ptr::null_mut();
    };
    let menu = h.main_menu;
    if h.menu_bar.entries.is_empty() {
        let (plugins, compact) = (
            h.plugins_menu,
            crate::lang_prefs::compact_language_menu(app),
        );
        let mut entries = HashMap::new();
        let mut languages = 0;
        for item in &crate::resources::menu("IDR_M30_MENU").items {
            let MenuItem::Popup { text, items } = item else {
                continue;
            };
            // the template has the full Language menu, then the compact one
            languages += (text == "&Language") as i32;
            if text == "&Language" && (languages == 2) != compact || text == "▼" {
                continue;
            }
            let sub = if crate::app::is_plugins_menu(item) {
                plugins
            } else {
                // SAFETY: a new menu, owned by the one it goes into.
                let sub = unsafe { CreatePopupMenu() };
                fill(sub, items, &mut entries);
                sub
            };
            append(menu, MF_POPUP, sub as usize, text);
        }
        if let Some(h) = app.npp.host.as_mut() {
            h.menu_bar.entries = entries;
        }
    }
    refresh(app, menu);
    menu
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    // SAFETY: a menu of the host; the text is copied.
    unsafe { AppendMenuW(menu, MF_STRING | flags, id, win::wide(text).as_ptr()) };
}

fn fill(menu: HMENU, items: &[MenuItem], entries: &mut HashMap<i32, (String, Option<String>)>) {
    for item in items {
        match item {
            // SAFETY: a menu of the host.
            MenuItem::Separator => unsafe {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            },
            MenuItem::Item { text, id, .. } => {
                // Notepad++'s own shortcut goes: it may have been changed
                let text = text.split('\t').next().unwrap_or_default();
                append(menu, 0, *id as usize, text);
                entries.insert(*id, (text.to_owned(), None));
            }
            MenuItem::Popup { text, items } => {
                // SAFETY: a new menu, owned by the one it goes into.
                let sub = unsafe { CreatePopupMenu() };
                fill(sub, items, entries);
                append(menu, MF_POPUP, sub as usize, text);
            }
        }
    }
}

/// Check marks and shortcuts as they are now.
fn refresh(app: &mut App, menu: HMENU) {
    let Some(h) = app.npp.host.as_mut() else {
        return;
    };
    let mut entries = std::mem::take(&mut h.menu_bar.entries);
    for (&id, (text, known)) in &mut entries {
        let checked = app.command_checked(id);
        let keys = app.shortcut_text(id);
        let mark = if checked { MF_CHECKED } else { MF_UNCHECKED };
        // SAFETY: the host's menu; an entry a plugin took out is not found.
        unsafe {
            let state = GetMenuState(menu, id as u32, MF_BYCOMMAND);
            if state == u32::MAX {
                continue;
            }
            if *known != keys {
                let label = match &keys {
                    Some(k) => win::wide(&format!("{text}\t{k}")),
                    None => win::wide(text),
                };
                let flags = MF_BYCOMMAND | MF_STRING | state & (MF_GRAYED | MF_DISABLED);
                ModifyMenuW(menu, id as u32, flags, id as usize, label.as_ptr());
                known.clone_from(&keys);
            }
            CheckMenuItem(menu, id as u32, MF_BYCOMMAND | mark);
        }
    }
    if let Some(h) = app.npp.host.as_mut() {
        h.menu_bar.entries = entries;
    }
}

// ----- commands --------------------------------------------------------------

thread_local! {
    /// A `WM_COMMAND` arrived at NotepadEX: the plugins had their say.
    static ARRIVED: Cell<bool> = const { Cell::new(false) };
}

/// Runs a command that came to the main window as a message.
pub fn arrived(app: &mut App, id: i32) {
    let before = ARRIVED.with(|a| a.replace(true));
    host::command(app, id);
    ARRIVED.with(|a| a.set(before));
}

/// Whether a plugin took over the messages of the main window.
fn taken_over(npp: HWND) -> bool {
    // SAFETY: the main window.
    let now = unsafe { GetWindowLongPtrW(npp, GWLP_WNDPROC) };
    now != win::main_proc as *const () as isize
}

pub fn intercept(app: &mut App, id: i32) -> bool {
    // the commands of a plugin are its own; those beyond Notepad++'s have
    // no place in the message, and no plugin knows them
    if ARRIVED.with(|a| a.replace(false)) || super::handles(id) || !(1..=0xFFFF).contains(&id) {
        return false;
    }
    let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
        return false;
    };
    if !taken_over(npp) {
        return false;
    }
    // SAFETY: a menu command, as Notepad++'s menu bar sends it.
    call(app, None, || unsafe {
        SendMessageW(npp, WM_COMMAND, id as usize, 0)
    });
    true
}

/// Tells the plugins that took over the main window's messages what a
/// Scintilla window tells its parent.
pub fn notify_parent(app: &mut App, n: &mut win::ScNotification) {
    let Some(npp) = app.npp.host.as_ref().map(|h| h.npp) else {
        return;
    };
    if taken_over(npp) {
        // SAFETY: the notification lives for the call.
        call(app, None, || unsafe {
            SendMessageW(npp, WM_NOTIFY, n.nmhdr.id_from, &raw mut *n as isize)
        });
    }
}

/// Commands that keys mean something else for where text is edited: a panel
/// with a text field in it keeps them.
const OF_TEXT: [i32; 7] = [
    cmd::IDM_EDIT_CUT,
    cmd::IDM_EDIT_COPY,
    cmd::IDM_EDIT_PASTE,
    cmd::IDM_EDIT_DELETE,
    cmd::IDM_EDIT_SELECTALL,
    cmd::IDM_EDIT_UNDO,
    cmd::IDM_EDIT_REDO,
];

/// The command of a key that NotepadEX's editor reads itself, where
/// Notepad++ has a shortcut.
fn of_editor(pressed: &egui::KeyboardShortcut) -> Option<i32> {
    use egui::{Key, Modifiers};
    let m = pressed.modifiers;
    let is = |other| m.matches_exact(other);
    let ctrl = is(Modifiers::CTRL) || is(Modifiers::COMMAND);
    Some(match pressed.logical_key {
        Key::Z if ctrl => cmd::IDM_EDIT_UNDO,
        Key::Z if is(Modifiers::CTRL | Modifiers::SHIFT) => cmd::IDM_EDIT_REDO,
        Key::Y if ctrl => cmd::IDM_EDIT_REDO,
        Key::X if ctrl => cmd::IDM_EDIT_CUT,
        Key::C | Key::Insert if ctrl => cmd::IDM_EDIT_COPY,
        Key::V if ctrl => cmd::IDM_EDIT_PASTE,
        Key::A if ctrl => cmd::IDM_EDIT_SELECTALL,
        _ => return None,
    })
}

/// Runs the command of a key pressed in a plugin's window, as Notepad++'s
/// `TranslateAccelerator` does. True when there was one.
///
/// # Safety
/// `m` is a message of this thread.
pub unsafe fn accelerate(m: &MSG) -> bool {
    if !matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return false;
    }
    let Some(npp) = with_app(|app| app.npp.host.as_ref().map(|h| h.npp)).flatten() else {
        return false;
    };
    let in_panel = place::in_panel(npp, m.hwnd);
    if m.hwnd == npp || !in_panel && IsChild(npp, m.hwnd) == 0 {
        return false;
    }
    let vk = m.wParam as u16;
    let held = |k: u16| GetKeyState(i32::from(k)) < 0;
    let (ctrl, alt, shift) = (held(VK_CONTROL), held(VK_MENU), held(VK_SHIFT));
    // what writes text or moves in it stays with the window, AltGr too
    if !(VK_F1..=VK_F24).contains(&vk) && (!ctrl && !alt || ctrl && alt && !shift) {
        return false;
    }
    let Some(key) = u8::try_from(vk).ok().and_then(crate::shortcuts::key_of_vk) else {
        return false;
    };
    let pressed = egui::KeyboardShortcut::new(crate::shortcuts::modifiers(ctrl, alt, shift), key);
    let found = with_app(|app| {
        let mut all = app.shortcuts.iter();
        let id = all.find(|(s, _)| *s == pressed).map(|(_, id)| *id);
        // those of the editor itself, for what is in place of it
        let replaced = || (0..2).any(|view| place::is_replaced(app, view));
        let id = id.or_else(|| of_editor(&pressed).filter(|_| !in_panel && replaced()))?;
        app.command_enabled(id).then_some(id)
    });
    let Some(id) = found
        .flatten()
        .filter(|id| !in_panel || !OF_TEXT.contains(id))
    else {
        return false;
    };
    if (1..=0xFFFF).contains(&id) {
        // from an accelerator: 1 in the high word
        SendMessageW(npp, WM_COMMAND, id as usize | 1 << 16, 0);
    } else {
        with_app(|app| host::command(app, id));
    }
    true
}
