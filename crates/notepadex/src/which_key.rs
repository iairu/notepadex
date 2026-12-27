//! The which-key popup (Preferences > Keymap > "Show the keys that can
//! follow a prefix"): after a key that waits for another (Vim's `g`,
//! `z`, `d`..., Helix's space, `g`, `m`, Emacs's Ctrl+X), a box at the
//! bottom right lists the keys that can come next and what they do.

use crate::app::App;
use crate::vim::VKey::{self, *};

pub const WHICH_KEY: &str = "IDC_CHECK_WHICHKEY";

/// How long a prefix waits before the popup shows, in seconds: a quick
/// typist who knows the keys never sees it.
const DELAY: f64 = 0.4;

type Lines = Vec<(String, String)>;

fn lines(table: &[(&str, &str)]) -> Lines {
    table
        .iter()
        .map(|(k, w)| (k.to_string(), w.to_string()))
        .collect()
}

/// What the popup shows now: its title and lines.
fn current(app: &App) -> Option<(String, Lines)> {
    if app.tabs.is_empty() {
        return None;
    }
    if crate::vim::enabled(app) {
        if app.vim.mode.is_insert() || app.vim.cmdline.is_some() {
            return None;
        }
        return vim_hints(app.vim.pending_keys()).map(|(t, l)| (t.to_string(), lines(l)));
    }
    if crate::helix::enabled(app) {
        return app.helix.hints().map(|(t, l)| (t.to_string(), lines(l)));
    }
    app.chords.pending.map(|p| {
        (
            crate::shortcuts::shown(p),
            crate::keymap::chord_hints(crate::keymap::chosen(app), p),
        )
    })
}

/// Vim's table for the keys of a command being typed.
fn vim_hints(keys: &[VKey]) -> Option<(&'static str, &'static [(&'static str, &'static str)])> {
    // a register ("a) and a count come first
    let mut keys = keys;
    if let [Char('"'), _, rest @ ..] = keys {
        keys = rest;
    } else if keys == [Char('"')] {
        return Some(("Register", VIM_REGISTERS));
    }
    while let [Char('0'..='9'), rest @ ..] = keys {
        keys = rest;
    }
    let operator = |k: &VKey| matches!(k, Char('d' | 'c' | 'y' | '<' | '>' | '='));
    match keys {
        [Char('g')] => Some(("g", VIM_G)),
        [Char('z')] => Some(("z", VIM_Z)),
        [Char('m')] => Some(("Set mark", VIM_MARK)),
        [Char('\'' | '`')] => Some(("Jump to mark", VIM_MARK)),
        [Char('q')] => Some(("Record a macro into", VIM_MACRO)),
        [Char('@')] => Some(("Run the macro in", VIM_MACRO)),
        [k] if operator(k) => Some(("Operator", VIM_OPERATOR)),
        [Char('g'), Char('~' | 'u' | 'U' | 'q')] => Some(("Operator", VIM_OPERATOR)),
        [.., Char('i' | 'a')]
            if keys.len() >= 2 && (operator(&keys[0]) || keys[0] == Char('g')) =>
        {
            Some(("Text object", VIM_OBJECTS))
        }
        _ => None,
    }
}

const VIM_G: &[(&str, &str)] = &[
    ("g", "First line (or line N)"),
    ("_", "Last non-blank of the line"),
    ("0 / $", "Start / end of the screen line"),
    ("e / E", "End of the previous word / WORD"),
    ("j / k", "Down / up a screen line"),
    ("v", "Select the last Visual area again"),
    ("i", "Insert where Insert mode ended"),
    ("J", "Join lines without spaces"),
    ("~ u U", "Toggle / lower / upper case (operator)"),
    ("q", "Format lines (operator)"),
    ("*  #", "Search the word, not whole"),
];

const VIM_Z: &[(&str, &str)] = &[
    ("z / .", "Line at the middle of the screen"),
    ("t / Enter", "Line at the top"),
    ("b / -", "Line at the bottom"),
    ("o / c", "Open / close a fold"),
    ("a", "Toggle a fold"),
    ("R / M", "Open / close every fold"),
];

const VIM_OPERATOR: &[(&str, &str)] = &[
    ("w b e", "Words"),
    ("0 ^ $", "Line start, first non-blank, line end"),
    ("j k", "Lines down, up"),
    ("G gg", "To the last, first line"),
    ("f t F T", "To a character"),
    ("} {", "Paragraphs"),
    ("%", "To the matching bracket"),
    ("/ ?", "To a search match"),
    ("i a", "Inside, around a text object"),
    ("again", "The whole line (dd, cc, yy...)"),
];

const VIM_OBJECTS: &[(&str, &str)] = &[
    ("w / W", "Word / WORD"),
    ("s / p", "Sentence / paragraph"),
    ("( ) b", "Parentheses"),
    ("[ ]", "Brackets"),
    ("{ } B", "Braces"),
    ("< >", "Angle brackets"),
    ("\" ' `", "Quotes"),
    ("t", "Tag"),
];

const VIM_REGISTERS: &[(&str, &str)] = &[
    ("a - z", "Named registers (A - Z appends)"),
    ("\"", "The unnamed register"),
    ("0", "The last yank"),
    ("1 - 9", "The last deletes"),
    ("+ *", "The system clipboard"),
    ("_", "The black hole"),
    ("/", "The last search"),
];

const VIM_MARK: &[(&str, &str)] = &[
    ("a - z", "Marks of this document"),
    ("' `", "Where the last jump came from"),
    ("< >", "Start / end of the last Visual area"),
];

const VIM_MACRO: &[(&str, &str)] = &[("a - z", "A register"), ("@", "The last one (@@)")];

/// After the frame's panels: the popup, when a prefix has waited long
/// enough.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let on = app
        .dialogs
        .preference_page(crate::keymap::PAGE)
        .checked(WHICH_KEY);
    let now = ctx.input(|i| i.time);
    let Some((title, rows)) = current(app).filter(|_| on) else {
        app.chords.popup = None;
        return;
    };
    let since = match &app.chords.popup {
        Some((t, since)) if *t == title => *since,
        _ => {
            app.chords.popup = Some((title.clone(), now));
            now
        }
    };
    if now - since < DELAY {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(DELAY - (now - since)));
        return;
    }
    let visuals = ctx.global_style().visuals.clone();
    let accent = visuals.hyperlink_color;
    egui::Area::new(egui::Id::unique("which_key"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -40.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.label(egui::RichText::new(crate::native_lang::ui(&title).into_owned()).strong());
                ui.add_space(4.0);
                // two columns when the list is long
                let half = if rows.len() > 9 {
                    rows.len().div_ceil(2)
                } else {
                    rows.len()
                };
                egui::Grid::new("which_key_grid")
                    .num_columns(if rows.len() > half { 4 } else { 2 })
                    .spacing(egui::vec2(12.0, 3.0))
                    .show(ui, |ui| {
                        for i in 0..half {
                            for (k, what) in [rows.get(i), rows.get(i + half)].into_iter().flatten()
                            {
                                ui.label(egui::RichText::new(k).monospace().color(accent));
                                ui.label(crate::native_lang::ui(what).into_owned());
                            }
                            ui.end_row();
                        }
                    });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vim_prefixes() {
        assert_eq!(vim_hints(&[Char('g')]).unwrap().0, "g");
        assert_eq!(vim_hints(&[Char('3'), Char('d')]).unwrap().0, "Operator");
        assert_eq!(vim_hints(&[Char('d'), Char('i')]).unwrap().0, "Text object");
        assert_eq!(vim_hints(&[Char('"')]).unwrap().0, "Register");
        assert_eq!(
            vim_hints(&[Char('"'), Char('a'), Char('y')]).unwrap().0,
            "Operator"
        );
        assert!(vim_hints(&[]).is_none());
        assert!(vim_hints(&[Char('f')]).is_none());
    }
}
