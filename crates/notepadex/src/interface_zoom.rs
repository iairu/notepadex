//! Beyond Notepad++: View > Interface Zoom makes the menus, the toolbar, the
//! tabs, the panels, the dialogs and the status bar larger or smaller
//! together. The text of the editor keeps its size: View > Zoom, with its
//! keys and Ctrl+mouse wheel, is for that and stays as Notepad++ has it.
//!
//! egui scales everything it draws by one factor, so the editor's font is
//! made smaller by as much ([`App::editor_font_size`]).

use crate::app::App;
use egui::{Key, KeyboardShortcut, Modifiers};
use nex_rc::MenuItem;

pub const CMD_IN: i32 = 917_440;
pub const CMD_OUT: i32 = 917_441;
pub const CMD_RESTORE: i32 = 917_442;
pub const TITLE: &str = "Interface Zoom";

/// The commands of View > Interface Zoom.
pub const MENU: [(i32, &str); 3] = [
    (CMD_IN, "Zoom Interface In"),
    (CMD_OUT, "Zoom Interface Out"),
    (CMD_RESTORE, "Restore Default Interface Zoom"),
];

/// In percent.
pub const DEFAULT: i32 = 100;
pub const LEAST: i32 = 50;
pub const MOST: i32 = 300;
const STEP: i32 = 10;

pub fn handles(id: i32) -> bool {
    MENU.iter().any(|(c, _)| *c == id)
}

/// Ctrl+Alt with Page Up, Page Down and Home: not the keys of View > Zoom,
/// also not with Shift, and none that writes a letter with AltGr.
pub fn default_key(id: i32) -> Option<KeyboardShortcut> {
    let key = match id {
        CMD_IN => Key::PageUp,
        CMD_OUT => Key::PageDown,
        CMD_RESTORE => Key::Home,
        _ => return None,
    };
    Some(KeyboardShortcut::new(Modifiers::CTRL | Modifiers::ALT, key))
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let now = app.interface_zoom;
    app.interface_zoom = match id {
        // to the next whole step, from what settings.json may say
        CMD_IN => (now.div_euclid(STEP) + 1) * STEP,
        CMD_OUT => (now - 1).div_euclid(STEP) * STEP,
        _ => DEFAULT,
    }
    .clamp(LEAST, MOST);
    app.notify(ctx, format!("{TITLE}: {}%", app.interface_zoom));
    apply(app, ctx);
}

/// What `config.xml` or `settings.json` say, as percent.
pub fn read(v: &str) -> Option<i32> {
    v.trim().parse::<i32>().ok().map(|z| z.clamp(LEAST, MOST))
}

/// The window that is shown before the program is there has its zoom too.
#[cfg(not(target_arch = "wasm32"))]
pub fn at_start(stored: &crate::config::Values, ctx: &egui::Context) {
    if let Some(zoom) = stored
        .get("GUIConfig/NotepadEXView/interfaceZoom")
        .and_then(|v| read(v))
    {
        ctx.set_zoom_factor(zoom as f32 / 100.0);
    }
}

/// The zoom that was chosen, or that the settings say now, counts from the
/// next pass on.
pub fn apply(app: &App, ctx: &egui::Context) {
    let factor = app.interface_zoom as f32 / 100.0;
    if ctx.zoom_factor() != factor {
        ctx.set_zoom_factor(factor);
    }
}

/// Whether `item` is View > Zoom, which the menu goes below.
pub fn goes_below(item: &MenuItem) -> bool {
    matches!(item, MenuItem::Popup { text, .. } if text == "&Zoom")
}

pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    use crate::scroll_menu::UiExt as _;
    ui.scroll_menu_button(TITLE, |ui| {
        for (id, title) in MENU {
            let mut button = egui::Button::new(title);
            if let Some(s) = app.shortcut_text(id) {
                button = button.shortcut_text(s);
            }
            if ui.add(button).clicked() {
                *clicked = Some(id);
            }
        }
        ui.separator();
        ui.weak(format!("Now {}%", app.interface_zoom));
    });
}
