//! Beyond Notepad++: word wrap at a set column, with a ruler there.
//!
//! View > Word Wrap Column picks where wrapped lines break: at the window
//! edge (Notepad++'s only choice), or at column 72, 80, 100, 120 or any
//! other, as VS Code's `wordWrapColumn` (bounded by the window, so no text
//! goes past the edge). A ruler (a vertical edge) shows at that column.
//! Center Wrapped Text puts the column in the middle of the room beside the
//! margins, which stay at the left; the length of the lines is the same. A
//! file's `.editorconfig` `max_line_length` wins over the menu for that
//! file, as EditorConfig wins over Preferences elsewhere. The columns of
//! Preferences > Margins/Border/Edge > Vertical Edge Settings stay rulers
//! of their own.

use crate::app::App;
use crate::scroll_menu::UiExt as _;

pub const CMD_WINDOW_WIDTH: i32 = 907_300;
/// The fixed columns: `CMD_COLUMN + i` is `COLUMNS[i]`.
pub const CMD_COLUMN: i32 = 907_301;
pub const COLUMNS: [u16; 4] = [72, 80, 100, 120];
pub const CMD_CUSTOM: i32 = 907_310;
pub const CMD_RULER: i32 = 907_311;
pub const CMD_CENTER: i32 = 907_312;

/// The widest column the menu takes.
pub const MAX_COLUMN: u16 = 10_000;

/// Where wrapped lines break and whether a ruler shows there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrapColumn {
    /// The menu's column; 0 is the window edge.
    pub column: u16,
    /// Show Ruler at Wrap Column.
    pub ruler: bool,
    /// Center Wrapped Text.
    pub center: bool,
    /// The document's `.editorconfig` `max_line_length`.
    pub editorconfig: Option<u16>,
}

impl Default for WrapColumn {
    fn default() -> Self {
        WrapColumn {
            column: 0,
            ruler: true,
            center: false,
            editorconfig: None,
        }
    }
}

impl WrapColumn {
    /// The column lines wrap at, when not the window edge.
    pub fn column(&self) -> Option<u16> {
        self.editorconfig
            .or((self.column > 0).then_some(self.column))
    }

    /// The columns a wrapped row holds, given the `room` beside the
    /// margins: the set column, but never more than fit.
    pub fn wrap_cols(&self, room: usize) -> usize {
        match self.column() {
            Some(c) => (c as usize).min(room).max(1),
            None => room,
        }
    }

    /// How far a wrapped document moves right to be in the middle of the
    /// `room` beside the margins, when its rows are `wide`.
    pub fn center(&self, room: f32, wide: f32) -> f32 {
        if self.center && self.column().is_some() {
            ((room - wide) / 2.0).floor().max(0.0)
        } else {
            0.0
        }
    }

    /// Where the wrap column's ruler goes, when it shows.
    pub fn ruler_column(&self) -> Option<u16> {
        self.column().filter(|_| self.ruler)
    }
}

pub fn handles(id: i32) -> bool {
    (CMD_WINDOW_WIDTH..=CMD_CENTER).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let mut out = vec![(
        "View: Word Wrap Column: Window Width".to_string(),
        CMD_WINDOW_WIDTH,
    )];
    for (i, c) in COLUMNS.iter().enumerate() {
        out.push((
            format!("View: Word Wrap Column: Column {c}"),
            CMD_COLUMN + i as i32,
        ));
    }
    out.push((
        "View: Word Wrap Column: Custom Column...".to_string(),
        CMD_CUSTOM,
    ));
    out.push(("View: Show Ruler at Wrap Column".to_string(), CMD_RULER));
    out.push(("View: Center Wrapped Text".to_string(), CMD_CENTER));
    out.into_iter()
}

/// View > Word Wrap Column, under View > Word wrap.
pub fn menu(app: &App, ui: &mut egui::Ui, clicked: &mut Option<i32>) {
    ui.scroll_menu_button("Word Wrap Column", |ui| {
        let item = |ui: &mut egui::Ui, label: String, id: i32, clicked: &mut Option<i32>| {
            let label = if checked(app, id) {
                format!("✔ {label}")
            } else {
                label
            };
            if ui.button(label).clicked() {
                *clicked = Some(id);
            }
        };
        item(
            ui,
            crate::native_lang::ui("Window Width").into_owned(),
            CMD_WINDOW_WIDTH,
            clicked,
        );
        for (i, c) in COLUMNS.iter().enumerate() {
            item(
                ui,
                crate::said!("Column {c}"),
                CMD_COLUMN + i as i32,
                clicked,
            );
        }
        let custom = match app.settings.wrap.column {
            c if c > 0 && !COLUMNS.contains(&c) => crate::said!("Custom Column ({c})..."),
            _ => "Custom Column...".to_string(),
        };
        item(ui, custom, CMD_CUSTOM, clicked);
        ui.separator();
        item(ui, "Show Ruler at Wrap Column".into(), CMD_RULER, clicked);
        // (lines as long as the window is wide have no middle to go to)
        ui.add_enabled_ui(app.settings.wrap.column().is_some(), |ui| {
            item(
                ui,
                crate::native_lang::ui("Center Wrapped Text").into_owned(),
                CMD_CENTER,
                clicked,
            );
        });
        if let Some(n) = app.settings.wrap.editorconfig {
            ui.separator();
            ui.add_enabled(
                false,
                egui::Button::new(format!(".editorconfig: max_line_length = {n}")),
            );
        }
    });
}

pub fn checked(app: &App, id: i32) -> bool {
    let w = app.settings.wrap;
    match id {
        CMD_WINDOW_WIDTH => w.column == 0,
        CMD_CUSTOM => w.column > 0 && !COLUMNS.contains(&w.column),
        CMD_RULER => w.ruler,
        CMD_CENTER => w.center,
        id => COLUMNS
            .get((id - CMD_COLUMN) as usize)
            .is_some_and(|c| *c == w.column),
    }
}

pub fn run(app: &mut App, id: i32) {
    match id {
        CMD_WINDOW_WIDTH => app.settings.wrap.column = 0,
        CMD_CUSTOM => {
            let column = match app.settings.wrap.column {
                0 => 80,
                c => c,
            };
            CUSTOM.with(|c| *c.borrow_mut() = Some((column.to_string(), true)));
        }
        CMD_RULER => app.settings.wrap.ruler = !app.settings.wrap.ruler,
        CMD_CENTER => app.settings.wrap.center = !app.settings.wrap.center,
        id => {
            if let Some(c) = COLUMNS.get((id - CMD_COLUMN) as usize) {
                app.settings.wrap.column = *c;
            }
        }
    }
}

thread_local! {
    /// The Custom Column box while it is open: its text and whether it
    /// still has to take the focus.
    static CUSTOM: std::cell::RefCell<Option<(String, bool)>> = const { std::cell::RefCell::new(None) };
}

/// A column typed in the Custom Column box.
pub fn parse_column(text: &str) -> Option<u16> {
    text.trim()
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=MAX_COLUMN).contains(n))
}

/// Each frame: the Custom Column box, when open.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some((mut text, mut focus)) = CUSTOM.with(|c| c.borrow_mut().take()) else {
        return;
    };
    let (mut ok, mut close) = (false, false);
    egui::Window::new("Word Wrap Column")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
        .show(ctx, |ui| {
            ui.label("Wrap lines at column:");
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(120.0));
            if focus {
                r.request_focus();
                focus = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                ok = true;
            }
            let valid = parse_column(&text).is_some();
            if !valid {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("A number from 1 to {MAX_COLUMN}"),
                );
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(valid, egui::Button::new("OK")).clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        });
    match parse_column(&text) {
        Some(c) if ok => {
            app.settings.wrap.column = c;
            ctx.request_repaint();
        }
        _ if close => {}
        // still open (Enter on a number out of range keeps it open)
        _ => CUSTOM.with(|c| *c.borrow_mut() = Some((text, focus))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_width_by_default() {
        let w = WrapColumn::default();
        assert_eq!(w.column(), None);
        assert_eq!(w.wrap_cols(90), 90);
        assert_eq!(w.ruler_column(), None);
    }

    #[test]
    fn a_set_column_is_bounded_by_the_window() {
        let w = WrapColumn {
            column: 80,
            ..Default::default()
        };
        assert_eq!(w.wrap_cols(120), 80);
        assert_eq!(w.wrap_cols(60), 60);
        assert_eq!(w.ruler_column(), Some(80));
        let w = WrapColumn { ruler: false, ..w };
        assert_eq!(w.ruler_column(), None);
    }

    #[test]
    fn editorconfig_wins_over_the_menu() {
        let w = WrapColumn {
            column: 80,
            ruler: true,
            center: false,
            editorconfig: Some(100),
        };
        assert_eq!(w.column(), Some(100));
        assert_eq!(w.wrap_cols(200), 100);
        let w = WrapColumn { column: 0, ..w };
        assert_eq!(w.ruler_column(), Some(100));
    }

    #[test]
    fn only_a_set_column_is_centered() {
        let w = WrapColumn {
            center: true,
            ..Default::default()
        };
        assert_eq!(w.center(900.0, 640.0), 0.0);
        let w = WrapColumn { column: 80, ..w };
        assert_eq!(w.center(901.0, 640.0), 130.0);
        assert_eq!(w.center(600.0, 640.0), 0.0);
        let w = WrapColumn { center: false, ..w };
        assert_eq!(w.center(901.0, 640.0), 0.0);
    }

    #[test]
    fn custom_columns_are_numbers_in_range() {
        assert_eq!(parse_column(" 88 "), Some(88));
        assert_eq!(parse_column("0"), None);
        assert_eq!(parse_column("x"), None);
        assert_eq!(parse_column("10001"), None);
    }
}
