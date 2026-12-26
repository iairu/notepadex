//! Beyond Notepad++: two ways to write without anything in the way. View >
//! Zen Mode fills the screen with the text alone, in a column in the middle:
//! no bars, no panels, no margins and no scroll bar. View > Typewriter Mode
//! keeps the line with the caret in the middle of the window while the text
//! moves under it, as the paper does in a typewriter. Each works alone, and
//! both together.
//!
//! Notepad++'s own Distraction Free Mode (crate::view_ops) stays as it is:
//! it keeps the margins and the panels.

use crate::app::App;
use crate::editor::EditorSettings;
use crate::panels::PutAway;
use egui::{Event, Key, KeyboardShortcut, Modifiers, ViewportCommand};

pub const CMD_ZEN: i32 = 917_420;
pub const CMD_TYPEWRITER: i32 = 917_421;
pub const TITLE: &str = "Zen Mode";
pub const TYPEWRITER_TITLE: &str = "Typewriter Mode";

/// The commands of the View menu, under Distraction Free Mode.
pub const MENU: [(i32, &str); 2] = [(CMD_ZEN, TITLE), (CMD_TYPEWRITER, TYPEWRITER_TITLE)];

/// Seconds between two presses of Esc that leave Zen Mode. One alone does
/// not: Esc also closes lists and drops selections.
const TWICE: f64 = 0.8;
/// Seconds the way out is shown for.
const HINT: f64 = 4.0;

/// What Zen Mode remembers while it is on.
#[derive(Default)]
pub struct Zen {
    /// The panels that were open, which come back with the bars.
    pub panels: PutAway,
    /// The Search results window was open.
    results: bool,
    /// The way out is on the screen until then.
    hint_until: f64,
    /// When Esc was pressed last, with no other key since.
    escape: Option<f64>,
}

pub fn handles(id: i32) -> bool {
    MENU.iter().any(|(c, _)| *c == id)
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_ZEN => app.modes.zen,
        _ => app.settings.typewriter,
    }
}

/// Shift+F11, beside F11 for the full screen; Ctrl+Shift+F11.
pub fn default_key(id: i32) -> Option<KeyboardShortcut> {
    match id {
        CMD_ZEN => Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::F11)),
        CMD_TYPEWRITER => Some(KeyboardShortcut::new(
            Modifiers::CTRL | Modifiers::SHIFT,
            Key::F11,
        )),
        _ => None,
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_TYPEWRITER {
        app.settings.typewriter = !app.settings.typewriter;
        return;
    }
    if app.modes.zen {
        leave(app, ctx);
        return;
    }
    app.modes.zen = true;
    // the one takes the place of the other
    app.modes.distraction_free = false;
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
    let now = ctx.input(|i| i.time);
    app.zen = Zen {
        panels: app.panels.put_away(),
        results: std::mem::take(&mut app.find_results.open),
        hint_until: now + HINT,
        escape: None,
    };
    crate::a11y::announce(ctx, hint(app));
    app.tab().view.focus = true;
}

/// Back to the window as it was.
pub fn leave(app: &mut App, ctx: &egui::Context) {
    app.modes.zen = false;
    let was = std::mem::take(&mut app.zen);
    app.panels.put_back(was.panels);
    app.find_results.open |= was.results;
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(app.modes.fills_screen()));
    app.tab().view.focus = true;
}

/// Vim and Helix press Esc all the time: it does not leave Zen Mode there.
fn escape_leaves(app: &App) -> bool {
    !crate::vim::enabled(app) && !crate::helix::enabled(app)
}

fn hint(app: &App) -> String {
    let key = app.shortcut_text(CMD_ZEN).filter(|k| !k.is_empty());
    let way = match (escape_leaves(app), key) {
        (true, Some(k)) => format!("press Esc twice or {k} to leave"),
        (true, None) => "press Esc twice to leave".into(),
        (false, Some(k)) => format!("press {k} to leave"),
        (false, None) => "the command palette leaves it".into(),
    };
    format!("{TITLE}: {way}")
}

/// After the editor has had the keys: Esc pressed twice leaves Zen Mode.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.modes.zen {
        return;
    }
    let now = ctx.input(|i| i.time);
    if escape_leaves(app) {
        let mut twice = false;
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.is_none() => {
                        twice |= app.zen.escape.is_some_and(|t| now - t <= TWICE);
                        app.zen.escape = Some(now);
                    }
                    Event::Text(_) | Event::Key { pressed: true, .. } => app.zen.escape = None,
                    _ => {}
                }
            }
        });
        if twice {
            leave(app, ctx);
            return;
        }
    }
    let left = app.zen.hint_until - now;
    if left <= 0.0 {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    let text = hint(app);
    egui::Area::new(egui::Id::unique("zen_hint"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -32.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.add(egui::Label::new(text).extend());
            });
        });
}

/// Zen Mode: what the editor leaves out beside the text.
pub fn editor_settings(s: &mut EditorSettings) {
    let p = &mut s.prefs;
    p.zen = true;
    p.current_line = crate::editing_prefs::LineIndicator::None;
    p.fold_style = crate::editing_prefs::FoldStyle::None;
    p.border = 0;
    p.edge_line = false;
    p.edge_background = false;
    p.line_numbers = false;
    p.bookmark_margin = false;
    p.history_margin = false;
    p.history_text = false;
}
