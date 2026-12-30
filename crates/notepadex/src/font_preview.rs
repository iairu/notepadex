//! The two previews of Preferences > Fonts: a few lines of code in the
//! editor's font as it is set, in the light and in the dark colours, drawn
//! as the editor draws them (weight, ligatures, fallback fonts, emoji, line
//! height and letter spacing included).

use crate::editor_font::{bold_of, emoji_of, Style};
use crate::syntax::{Paint, Syntax};
use crate::theme::{EditorColors, Mode, Theme, Tone};
use egui::text::{LayoutJob, TextFormat};
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Stroke, StrokeKind, Ui};
use nex_syntax::StyleSheet;
use std::sync::Arc;

pub const LIGHT: &str = "IDC_FONTS_PREVIEW_LIGHT";
pub const DARK: &str = "IDC_FONTS_PREVIEW_DARK";

#[derive(Clone, Copy)]
enum Token {
    Plain,
    Comment,
    Keyword,
    Text,
    Number,
    Operator,
    Emoji,
}

const TOKENS: usize = 6;

/// The style of each token in a Notepad++ theme's C++, and in a Zed theme.
const STYLES: [(&str, &str); TOKENS] = [
    ("DEFAULT", "variable"),
    ("COMMENT LINE", "comment"),
    ("INSTRUCTION WORD", "keyword"),
    ("STRING", "string"),
    ("NUMBER", "number"),
    ("OPERATOR", "operator"),
];

/// What tells fonts apart: 0O, 1lI|, accents, ligatures and an emoji.
const LINES: &[&[(&str, Token)]] = {
    use Token::*;
    &[
        &[("// 0O 1lI| {} žluťoučký kůň ", Comment), ("😀", Emoji)],
        &[
            ("if", Keyword),
            (" (a ", Plain),
            ("!=", Operator),
            (" b ", Plain),
            ("&&", Operator),
            (" c ", Plain),
            (">=", Operator),
            (" ", Plain),
            ("42", Number),
            (") {", Plain),
        ],
        &[
            ("    print", Plain),
            ("(", Operator),
            ("\"Hello => World\"", Text),
            (");", Operator),
        ],
        &[("}", Plain)],
    ]
};

/// The colours of a preview.
#[derive(Clone)]
struct Look {
    colors: EditorColors,
    paints: [Option<Paint>; TOKENS],
}

fn color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn paints(sheet: &StyleSheet) -> [Option<Paint>; TOKENS] {
    STYLES.map(|(name, _)| {
        let s = sheet.named("cpp", name)?;
        Some(Paint {
            color: color(s.fg?),
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
        })
    })
}

/// The look of a Zed theme.
fn extension_look(def: &nex_ext::ThemeDef) -> Look {
    // changed in the Style Configurator: as it is there
    let changed = crate::zed_theme::customized(&def.name)
        .then(|| StyleSheet::parse(&crate::zed_theme::xml(def)).ok())
        .flatten();
    let own = |capture: &str| {
        let c = def.syntax_color(capture)?;
        Some(Paint {
            color: Color32::from_rgb(c.r, c.g, c.b),
            bold: false,
            italic: false,
            underline: false,
        })
    };
    Look {
        colors: Theme::from_extension(def).editor,
        paints: match changed {
            Some(sheet) => paints(&sheet),
            None => STYLES.map(|(_, capture)| own(capture)),
        },
    }
}

/// The look of the mode the program is not in: its default theme's.
fn other_look(dark: bool, store: &nex_ext::Store) -> Look {
    if store.high_contrast {
        return extension_look(nex_ext::builtin::high_contrast(dark));
    }
    let name = if dark {
        nex_ext::DEFAULT_DARK_THEME
    } else {
        nex_ext::DEFAULT_LIGHT_THEME
    };
    let def = store.themes().into_iter().find(|(_, _, t)| t.name == name);
    match def.filter(|_| !store.state.built_in) {
        Some((_, _, def)) => extension_look(def),
        None => default_look(dark),
    }
}

/// NotepadEX's own colours (Preferences > Dark Mode).
fn default_look(dark: bool) -> Look {
    let mode = if dark {
        Mode::Dark(Tone::Black)
    } else {
        Mode::Light
    };
    let xml = crate::syntax::default_theme_xml(dark);
    let paints = StyleSheet::parse(&xml).map_or([None; TOKENS], |s| paints(&s));
    Look {
        colors: Theme::new(mode).editor,
        paints,
    }
}

pub struct Preview {
    /// Light, dark.
    looks: Arc<[Look; 2]>,
    style: Style,
    size: f32,
}

impl Preview {
    /// In the editor's font as it is now: `style`, `base` its size without
    /// the zoom.
    pub fn new(
        ctx: &egui::Context,
        syntax: &Syntax,
        theme: &Theme,
        store: &nex_ext::Store,
        style: Style,
        base: Option<f32>,
    ) -> Preview {
        // the themes are files: read again when one changed
        type Kept = ((u64, Mode, bool), Arc<[Look; 2]>);
        let id = egui::Id::unique("font-preview-looks");
        let key = (syntax.theme_changes(), theme.mode, store.high_contrast);
        let kept = ctx
            .data(|d| d.get_temp::<Kept>(id))
            .filter(|(k, _)| *k == key);
        let looks = match kept {
            Some((_, looks)) => looks,
            None => {
                let looks = Arc::new([false, true].map(|dark| {
                    if dark != theme.is_dark() {
                        return other_look(dark, store);
                    }
                    // the theme in use
                    let paints = match (syntax.sheet(), store.theme()) {
                        (Some(sheet), _) => paints(sheet),
                        (None, Some(def)) => extension_look(def).paints,
                        _ => [None; TOKENS],
                    };
                    Look {
                        colors: syntax.editor_colors(theme.editor),
                        paints,
                    }
                }));
                ctx.data_mut(|d| d.insert_temp::<Kept>(id, (key, looks.clone())));
                looks
            }
        };
        Preview {
            looks,
            style,
            size: base.unwrap_or(crate::app::DEFAULT_FONT_SIZE),
        }
    }

    /// Draws the previews over their places in the page `dlg`.
    pub fn show(&self, ui: &mut Ui, dlg: &nex_rc::Dialog, origin: egui::Pos2) {
        for (id, name, look) in [
            (LIGHT, "Light", &self.looks[0]),
            (DARK, "Dark", &self.looks[1]),
        ] {
            if let Some(c) = dlg.control(id) {
                let rect = crate::dialog::rect_px(origin, c);
                self.pane(ui, rect, name, look);
            }
        }
    }

    fn pane(&self, ui: &mut Ui, rect: Rect, name: &str, look: &Look) {
        let k = &look.colors;
        let title = crate::native_lang::title(name);
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("font-preview", name)),
            egui::Sense::hover(),
        );
        crate::a11y::text_label(&resp, &format!("{title}: preview of the editor's font"));
        let clip = rect.intersect(ui.clip_rect());
        let painter = ui.painter().with_clip_rect(clip);
        painter.rect_filled(rect, crate::dialog::RADIUS, k.bg);
        let font = self.style.font(self.size, false);
        let (advance, natural) = ui.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let col = self.style.column(ui, &font, advance);
        let row = self.style.row(natural);
        let lead = ((row - natural.ceil()) / 2.0).round();
        let margin = Rect::from_min_size(rect.min, vec2(col * 2.0 + 8.0, rect.height()));
        painter.rect_filled(margin, crate::dialog::RADIUS, k.margin_bg);
        for (i, line) in LINES.iter().enumerate() {
            let y = rect.top() + 3.0 + i as f32 * row;
            if i == 1 {
                let band =
                    Rect::from_min_max(pos2(margin.right(), y), pos2(rect.right() - 1.0, y + row));
                painter.rect_filled(band, 0.0, k.current_line);
            }
            painter.text(
                pos2(margin.right() - 5.0, y + lead),
                Align2::RIGHT_TOP,
                (i + 1).to_string(),
                font.clone(),
                k.margin_fg,
            );
            let job = self.job(line, look, &font, col - advance);
            let galley = painter.layout_job(job);
            painter.galley(pos2(margin.right() + 4.0, y + lead), galley, k.fg);
        }
        // its name in the corner, over the text
        let small = FontId::proportional(crate::dialog::font().size - 1.0);
        let galley = painter.layout_no_wrap(title.into_owned(), small, k.margin_fg);
        let tag = Rect::from_min_size(
            rect.right_bottom() - galley.size() - vec2(12.0, 5.0),
            galley.size() + vec2(8.0, 2.0),
        );
        painter.rect_filled(tag, 3.0, k.margin_bg);
        painter.galley(tag.min + vec2(4.0, 1.0), galley, k.margin_fg);
        let border = ui.visuals().widgets.inactive.bg_stroke.color;
        painter.rect_stroke(
            rect,
            crate::dialog::RADIUS,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }

    fn job(&self, line: &[(&str, Token)], look: &Look, font: &FontId, spacing: f32) -> LayoutJob {
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        for (text, token) in line {
            let i = match token {
                Token::Emoji => 0,
                t => *t as usize,
            };
            let paint = match look.paints[i].filter(|_| i != 0) {
                Some(p) => self.style.apply(p),
                None => self.style.plain(look.colors.fg),
            };
            let emoji = matches!(token, Token::Emoji);
            let font = match emoji_of(font).filter(|_| emoji) {
                Some(e) => e,
                None if paint.bold => bold_of(font),
                None => font.clone(),
            };
            let mut format = TextFormat::simple(font, paint.color);
            if !emoji {
                format.extra_letter_spacing = spacing;
                format.italics = paint.italic;
                if paint.underline {
                    format.underline = Stroke::new(1.0, paint.color);
                }
            }
            job.append(text, 0.0, format);
        }
        job
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_default_themes_colour_the_preview() {
        for dark in [false, true] {
            let look = default_look(dark);
            assert!(look.paints[1..].iter().all(Option::is_some), "{dark}");
            let bg = look.colors.bg;
            assert_eq!(bg.r() < 128, dark);
        }
    }
}
