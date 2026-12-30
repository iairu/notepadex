//! Colour themes. NotepadEX has the modes of Notepad++ (Preferences >
//! Dark Mode): light, and dark in one of seven tones. Every part of the
//! window draws from the active [`Theme`]: the title bar, menus, toolbar,
//! tabs, editor, status bar and dialogs.
//!
//! The dark colours are those of `NppDarkMode.cpp`; the editor's are the
//! global styles of `stylers.model.xml` and `DarkModeDefault.xml`.

use crate::contrast::{ratio as contrast, HIGH, USUAL};
use egui::{Color32, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Black,
    Red,
    Green,
    Blue,
    Purple,
    Cyan,
    Olive,
    /// Preferences > Dark Mode > Customized: the twelve colours of its
    /// pickers, in the order of [`CUSTOM_COLOURS`].
    Customized([u32; 12]),
}

/// The colours of Customized, in `NppDarkMode::Colors` order, with the
/// label of their picker on the Dark Mode page.
pub const CUSTOM_COLOURS: [(&str, &str); 12] = [
    ("background", "IDD_CUSTOMIZED_COLOR1_STATIC"),
    ("softerBackground", "IDD_CUSTOMIZED_COLOR3_STATIC"),
    ("hotBackground", "IDD_CUSTOMIZED_COLOR2_STATIC"),
    ("pureBackground", "IDD_CUSTOMIZED_COLOR4_STATIC"),
    ("errorBackground", "IDD_CUSTOMIZED_COLOR5_STATIC"),
    ("text", "IDD_CUSTOMIZED_COLOR6_STATIC"),
    ("darkerText", "IDD_CUSTOMIZED_COLOR7_STATIC"),
    ("disabledText", "IDD_CUSTOMIZED_COLOR8_STATIC"),
    ("linkText", "IDD_CUSTOMIZED_COLOR10_STATIC"),
    ("edge", "IDD_CUSTOMIZED_COLOR9_STATIC"),
    ("hotEdge", "IDD_CUSTOMIZED_COLOR11_STATIC"),
    ("disabledEdge", "IDD_CUSTOMIZED_COLOR12_STATIC"),
];

/// `NppDarkMode.cpp`'s black colours (`darkColors`).
const DARK_COLOURS: [u32; 12] = [
    0x202020, 0x383838, 0x454545, 0x202020, 0xB00000, 0xE0E0E0, 0xC0C0C0, 0x808080, 0xFFFF00,
    0x646464, 0x9B9B9B, 0x484848,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark(Tone),
}

/// Colours of the editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorColors {
    pub bg: Color32,
    pub fg: Color32,
    pub current_line: Color32,
    pub selection: Color32,
    pub margin_bg: Color32,
    pub margin_fg: Color32,
    pub fold_margin: Color32,
    /// The fold markers: their lines and signs, and the inside of their
    /// boxes and circles (Global Styles > Fold), and the markers of the
    /// fold that holds the caret (Fold active).
    pub fold_fg: Color32,
    pub fold_fill: Color32,
    pub fold_active: Color32,
    pub whitespace: Color32,
    pub indent_guide: Color32,
    pub brace: Color32,
    pub bad_brace: Color32,
    pub caret: Color32,
    /// Vertical edge (Preferences > Margins/Border/Edge).
    pub edge: Color32,
    /// Selected text, when Preferences > Editing 1 applies a custom
    /// colour to it.
    pub selected_fg: Color32,
    /// Line endings and non-printing characters with a custom colour
    /// (Preferences > Editing 2).
    pub eol_custom: Color32,
    pub npc_custom: Color32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    /// The colours come from an extension theme (see
    /// [`Theme::from_extension`]); `mode` then only says light or dark.
    pub extension: bool,
    /// It is one of the two for high contrast (crate::contrast).
    pub high_contrast: bool,
    /// Window, panel and title bar background.
    pub bg: Color32,
    /// Buttons and inactive tabs.
    pub soft_bg: Color32,
    /// Whatever the pointer is over.
    pub hot_bg: Color32,
    /// Edit fields, lists and the active tab.
    pub ctrl_bg: Color32,
    /// Dialogs and floating windows.
    pub dialog_bg: Color32,
    /// Error messages and fields that found nothing.
    pub error: Color32,
    pub text: Color32,
    pub dim_text: Color32,
    pub disabled_text: Color32,
    pub link: Color32,
    /// Outlines of controls.
    pub edge: Color32,
    pub hot_edge: Color32,
    /// Separator lines.
    pub line: Color32,
    /// Selected rows and selected text in fields.
    pub selection: Color32,
    /// Emphasis: matched characters and the cursor of the command palette.
    pub accent: Color32,
    pub editor: EditorColors,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The brand's signal yellow (docs/brand/tokens.css).
pub const SIGNAL: Color32 = rgb(0xFCEE0A);

impl Tone {
    /// The colours of a tone (`NppDarkMode::getDarkModeDefaultColors`):
    /// what Reset puts in the Customized pickers.
    pub fn colours(self) -> [u32; 12] {
        if let Tone::Customized(c) = self {
            return c;
        }
        let o = self.offset();
        let edge = if self == Tone::Black { 0 } else { 0x1C1C1C };
        let mut c = DARK_COLOURS;
        for i in [0, 1, 2, 3, 10, 11] {
            c[i] += o;
        }
        c[9] += edge + o;
        c
    }

    /// What Notepad++ adds to the black tone's colours.
    fn offset(self) -> u32 {
        match self {
            Tone::Black | Tone::Customized(_) => 0x000000,
            Tone::Red => 0x100000,
            Tone::Green => 0x001000,
            Tone::Blue => 0x000020,
            Tone::Purple => 0x100020,
            Tone::Cyan => 0x001020,
            Tone::Olive => 0x101000,
        }
    }
}

impl Theme {
    pub fn new(mode: Mode) -> Theme {
        match mode {
            Mode::Light => Theme {
                mode,
                extension: false,
                high_contrast: false,
                bg: rgb(0xF0F0F0),
                soft_bg: rgb(0xE1E1E1),
                hot_bg: rgb(0xE5F1FB),
                ctrl_bg: rgb(0xFFFFFF),
                dialog_bg: rgb(0xF0F0F0),
                error: rgb(0xC00000),
                text: rgb(0x000000),
                dim_text: rgb(0x606060),
                disabled_text: rgb(0x8A8A8A),
                link: rgb(0x0066CC),
                edge: rgb(0xADADAD),
                hot_edge: rgb(0x0078D7),
                line: rgb(0xD0D0D0),
                selection: rgb(0x91C9F7),
                accent: rgb(0x0066CC),
                editor: EditorColors {
                    bg: rgb(0xFFFFFF),
                    fg: rgb(0x000000),
                    current_line: rgb(0xE8E8FF),
                    selection: rgb(0xC0C0C0),
                    margin_bg: rgb(0xE4E4E4),
                    margin_fg: rgb(0x808080),
                    fold_margin: rgb(0xF2F2F2),
                    fold_fg: rgb(0x808080),
                    fold_fill: rgb(0xF3F3F3),
                    fold_active: rgb(0xFF0000),
                    whitespace: rgb(0xFFB56A),
                    indent_guide: rgb(0xC0C0C0),
                    brace: rgb(0xFF0000),
                    bad_brace: rgb(0x800000),
                    caret: rgb(0x8000FF),
                    edge: rgb(0x80FFFF),
                    selected_fg: rgb(0x000000),
                    eol_custom: rgb(0xDADADA),
                    npc_custom: rgb(0xFFB56A),
                },
            },
            Mode::Dark(Tone::Customized(c)) => {
                let base = Theme::new(Mode::Dark(Tone::Black));
                Theme {
                    mode,
                    bg: rgb(c[0]),
                    soft_bg: rgb(c[1]),
                    hot_bg: rgb(c[2]),
                    ctrl_bg: rgb(c[1]),
                    dialog_bg: rgb(c[3]),
                    error: rgb(c[4]),
                    text: rgb(c[5]),
                    dim_text: rgb(c[6]),
                    disabled_text: rgb(c[7]),
                    link: rgb(c[8]),
                    edge: rgb(c[9]),
                    hot_edge: rgb(c[10]),
                    line: rgb(c[11]),
                    ..base
                }
            }
            Mode::Dark(tone) => {
                let o = tone.offset();
                // the edges are lighter in the coloured tones
                let edge = if tone == Tone::Black { 0 } else { 0x1C1C1C };
                Theme {
                    mode,
                    extension: false,
                    high_contrast: false,
                    bg: rgb(0x202020 + o),
                    soft_bg: rgb(0x383838 + o),
                    hot_bg: rgb(0x454545 + o),
                    ctrl_bg: rgb(0x383838 + o),
                    dialog_bg: rgb(0x202020 + o),
                    error: rgb(0xB00000),
                    text: rgb(0xE0E0E0),
                    dim_text: rgb(0xA0A0A0),
                    disabled_text: rgb(0x808080),
                    link: rgb(0xFFFF00),
                    edge: rgb(0x646464 + edge + o),
                    hot_edge: rgb(0x9B9B9B + o),
                    line: rgb(0x454545 + o),
                    selection: rgb(0x5A5A5A + o),
                    accent: SIGNAL,
                    editor: EditorColors {
                        bg: rgb(0x3F3F3F),
                        fg: rgb(0xDCDCCC),
                        current_line: rgb(0x101010),
                        selection: rgb(0x585858),
                        margin_bg: rgb(0x0C0C0C),
                        margin_fg: rgb(0x8A8A8A),
                        fold_margin: rgb(0x101010),
                        fold_fg: rgb(0x707070),
                        fold_fill: rgb(0x101010),
                        fold_active: rgb(0x7F9F7F),
                        whitespace: rgb(0x5F5F5F),
                        indent_guide: rgb(0x4F5F5F),
                        brace: rgb(0xF0F9F9),
                        bad_brace: rgb(0xF09F9F),
                        caret: rgb(0x8FAF9F),
                        edge: rgb(0x4F5F5F),
                        selected_fg: rgb(0x000000),
                        eol_custom: rgb(0x808080),
                        npc_custom: rgb(0x5F5F5F),
                    },
                }
            }
        }
    }

    /// The theme of a zedex (Zed) extension theme. Window parts take the
    /// matching Zed style keys; what the theme leaves out comes from the
    /// built-in light or black theme. Translucent colours are painted over
    /// the editor background.
    pub fn from_extension(def: &nex_ext::ThemeDef) -> Theme {
        use nex_ext::{Appearance, Rgba};
        let high_contrast = nex_ext::builtin::is_high_contrast(def);
        let dark = def.appearance == Appearance::Dark;
        let base = Theme::new(if dark {
            Mode::Dark(Tone::Black)
        } else {
            Mode::Light
        });
        let to_rgba = |c: Color32| Rgba::rgb(c.r(), c.g(), c.b());
        let from = |c: Rgba| Color32::from_rgb(c.r, c.g, c.b);
        // the opaque ground everything is painted on
        let ground = def
            .style
            .get("editor.background")
            .or_else(|| def.style.get("background"))
            .map(|c| c.over(to_rgba(base.editor.bg)))
            .unwrap_or(to_rgba(base.editor.bg));
        let pick = |keys: &[&str], fallback: Color32| {
            def.color_over(keys, ground).map(from).unwrap_or(fallback)
        };
        let bg = pick(
            &["title_bar.background", "background", "panel.background"],
            base.bg,
        );
        // painted over the window rather than the editor
        let over_bg = |keys: &[&str], fallback: Color32| {
            keys.iter()
                .find_map(|k| def.style.get(*k))
                .map(|c| from(c.over(to_rgba(bg))))
                .unwrap_or(fallback)
        };
        let text = pick(&["text", "editor.foreground"], base.text);
        let editor_bg = from(ground);
        let editor_fg = pick(&["editor.foreground", "text"], base.editor.fg);
        let accent = pick(
            &["text.accent", "icon.accent", "border.focused"],
            base.accent,
        );
        let selection = def
            .selection
            .map(|c| from(c.over(ground)))
            .unwrap_or(base.editor.selection);
        let mut t = Theme {
            mode: if dark {
                Mode::Dark(Tone::Black)
            } else {
                Mode::Light
            },
            extension: true,
            high_contrast,
            bg,
            soft_bg: over_bg(&["element.background", "surface.background"], base.soft_bg),
            hot_bg: over_bg(&["element.hover", "ghost_element.hover"], base.hot_bg),
            ctrl_bg: over_bg(&["surface.background", "editor.background"], base.ctrl_bg),
            dialog_bg: bg,
            error: pick(&["error"], base.error),
            text,
            dim_text: pick(&["text.muted"], base.dim_text),
            disabled_text: pick(&["text.disabled", "text.placeholder"], base.disabled_text),
            link: pick(&["link_text.hover", "text.accent"], base.link),
            edge: over_bg(&["border"], base.edge),
            hot_edge: over_bg(&["border.focused", "border.selected"], base.hot_edge),
            line: over_bg(&["border.variant", "border"], base.line),
            selection: over_bg(
                &["element.selected", "ghost_element.selected"],
                base.selection,
            ),
            accent,
            editor: EditorColors {
                bg: editor_bg,
                fg: editor_fg,
                current_line: pick(&["editor.active_line.background"], base.editor.current_line),
                selection,
                margin_bg: pick(&["editor.gutter.background"], editor_bg),
                margin_fg: pick(&["editor.line_number"], base.editor.margin_fg),
                fold_margin: pick(&["editor.gutter.background"], editor_bg),
                fold_fg: pick(&["editor.line_number"], base.editor.fold_fg),
                fold_fill: pick(&["editor.gutter.background"], editor_bg),
                fold_active: pick(&["editor.active_line_number"], accent),
                whitespace: pick(&["editor.invisible"], base.editor.whitespace),
                indent_guide: pick(
                    &["editor.indent_guide", "editor.wrap_guide"],
                    base.editor.indent_guide,
                ),
                brace: pick(
                    &["editor.active_line_number", "text.accent"],
                    base.editor.brace,
                ),
                bad_brace: pick(&["error"], base.editor.bad_brace),
                caret: def.cursor.map(from).unwrap_or(accent),
                edge: pick(&["editor.wrap_guide"], base.editor.edge),
                selected_fg: editor_fg,
                eol_custom: pick(&["editor.invisible"], base.editor.eol_custom),
                npc_custom: pick(&["editor.invisible"], base.editor.npc_custom),
            },
        };
        // many themes have fainter ones, or some for their editor only
        t.dim_text = t.legible(t.dim_text);
        t.error = t.legible(t.error);
        t.link = t.legible(t.link);
        t
    }

    /// A colour of text, moved towards that of all text as far as it takes to
    /// read it wherever the interface has text (the editor is the theme's).
    fn legible(&self, color: Color32) -> Color32 {
        let least = if self.high_contrast { HIGH } else { USUAL };
        let grounds = [self.bg, self.ctrl_bg, self.soft_bg, self.hot_bg];
        (0..=10)
            .map(|step| color.lerp_to_gamma(self.text, step as f32 / 10.0))
            .find(|c| grounds.iter().all(|g| contrast(*c, *g) >= least))
            .unwrap_or(self.text)
    }

    /// Hints, shortcuts and what else is second to the rest.
    pub fn weak_text(&self) -> Color32 {
        self.legible(self.bg.lerp_to_gamma(self.text, 0.6))
    }

    /// Behind the selected text of input fields (and the chosen row of
    /// lists): the accent over the field, as strong as the text on it stays
    /// easy to read. [`Theme::selection`] is close to the fields' own colour
    /// in many dark themes.
    pub fn text_selection(&self) -> Color32 {
        if self.high_contrast {
            return self.selection;
        }
        let accent = match self.mode {
            // black's accent is the brand's yellow: Windows' blue instead
            Mode::Dark(_) if !self.extension => rgb(0x0078D7),
            Mode::Light if !self.extension => return self.selection,
            _ => self.accent,
        };
        (5..=12)
            .rev()
            .map(|step| self.ctrl_bg.lerp_to_gamma(accent, step as f32 / 20.0))
            // (with 4.5:1 it would not stand out in the default light theme)
            .find(|c| contrast(self.text, *c) >= 4.0)
            .unwrap_or_else(|| self.ctrl_bg.lerp_to_gamma(accent, 0.25))
    }

    /// Behind the icon of a toolbar button in dark themes: one that is
    /// switched on, or (`hot`) one under the pointer. Only a little lighter
    /// than the toolbar, since the icons are light: on the colours of
    /// other buttons and of selected text they are hard to make out.
    pub fn tool_fill(&self, hot: bool) -> Color32 {
        if self.high_contrast {
            return if hot { self.selection } else { self.hot_bg };
        }
        let step = if hot { 0.12 } else { 0.07 };
        self.bg.lerp_to_gamma(self.text, step)
    }

    pub fn is_dark(&self) -> bool {
        self.mode != Mode::Light
    }

    /// Colour of the logo in the title bar: the brand's yellow belongs to
    /// the default black theme; the other themes get a plain white or
    /// black mark.
    pub fn logo(&self) -> Color32 {
        if self.extension {
            return self.text;
        }
        match self.mode {
            Mode::Dark(Tone::Black) => SIGNAL,
            Mode::Dark(_) => Color32::WHITE,
            Mode::Light => Color32::BLACK,
        }
    }

    /// Makes egui's widgets (menus, buttons, fields, windows) use the theme.
    pub fn apply(&self, ctx: &egui::Context) {
        let t = *self;
        crate::roles::choose(t.is_dark(), t.high_contrast);
        ctx.set_theme(if t.is_dark() {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        ctx.all_styles_mut(|style| {
            let v = &mut style.visuals;
            *v = if t.is_dark() {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
            v.panel_fill = t.bg;
            v.window_fill = t.dialog_bg;
            v.error_fg_color = t.error;
            v.window_stroke = Stroke::new(1.0, t.edge);
            v.extreme_bg_color = t.ctrl_bg;
            v.faint_bg_color = t.soft_bg;
            v.hyperlink_color = t.link;
            v.window_corner_radius = 4.into();
            v.menu_corner_radius = 2.into();
            v.override_text_color = Some(t.text);
            v.weak_text_color = Some(t.weak_text());
            v.selection.bg_fill = t.text_selection();
            v.selection.stroke = Stroke::new(1.0, t.text);
            v.text_cursor.stroke.color = t.text;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, t.line);
            v.widgets.noninteractive.bg_fill = t.bg;
            let w = &mut v.widgets;
            for (state, fill, edge) in [
                (&mut w.inactive, t.soft_bg, t.edge),
                (&mut w.hovered, t.hot_bg, t.hot_edge),
                (&mut w.active, t.hot_bg, t.hot_edge),
                (&mut w.open, t.hot_bg, t.edge),
            ] {
                state.weak_bg_fill = fill;
                state.bg_fill = fill;
                state.bg_stroke = Stroke::new(1.0, edge);
                state.fg_stroke.color = t.text;
                state.corner_radius = 2.into();
            }
            w.noninteractive.corner_radius = 2.into();
            w.noninteractive.fg_stroke.color = t.text;
            if t.high_contrast {
                // text beside a menu or a window stays as it is
                v.popup_shadow = egui::Shadow::NONE;
                v.window_shadow = egui::Shadow::NONE;
            }
            if !t.is_dark() && !t.high_contrast {
                // the pressed blue of Windows buttons
                w.active.weak_bg_fill = rgb(0xCCE4F7);
                w.active.bg_fill = rgb(0xCCE4F7);
            }
        });
    }
}

/// `color`, moved towards `text` as far as it takes to read it on `bg`:
/// the links of some light themes are sky blue, for their editor only.
pub fn legible(color: Color32, bg: Color32, text: Color32) -> Color32 {
    let least = if crate::roles::high() { HIGH } else { 3.0 };
    (0..=10)
        .map(|step| color.lerp_to_gamma(text, step as f32 / 10.0))
        .find(|c| contrast(*c, bg) >= least)
        .unwrap_or(text)
}

/// Adds a slider whose rail shows on the window. egui paints the rail with
/// the fill of buttons and check boxes, which is all but the window's colour.
pub fn slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    let rail = slider_rail(ui.visuals());
    let fill = &mut ui.visuals_mut().widgets.inactive.bg_fill;
    let before = std::mem::replace(fill, rail);
    let resp = ui.add(slider);
    ui.visuals_mut().widgets.inactive.bg_fill = before;
    resp
}

/// The colour of a slider's rail: the edge of controls, as strong as it
/// takes to see it on the window.
fn slider_rail(v: &egui::Visuals) -> Color32 {
    legible(
        v.widgets.inactive.bg_stroke.color,
        v.window_fill,
        v.text_color(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_themes_colour_the_window() {
        let family = nex_ext::ThemeFamily::parse(
            r##"{"name":"T","themes":[{"name":"T","appearance":"light","style":{
                "editor.background":"#fafafaff","text":"#111111ff",
                "element.hover":"#00000020","players":[{"cursor":"#ff0000ff"}]}}]}"##,
        )
        .unwrap();
        let t = Theme::from_extension(&family.themes[0]);
        assert!(t.extension && !t.is_dark());
        assert_eq!(t.editor.bg, rgb(0xFAFAFA));
        assert_eq!(t.text, rgb(0x111111));
        assert_eq!(t.editor.caret, rgb(0xFF0000));
        // a translucent hover is painted over the window
        assert!(t.hot_bg.r() < t.bg.r());
        assert_eq!(t.logo(), t.text);
    }

    #[test]
    fn selected_text_of_fields_stands_out() {
        let tones = [
            Tone::Black,
            Tone::Red,
            Tone::Green,
            Tone::Blue,
            Tone::Purple,
            Tone::Cyan,
            Tone::Olive,
        ];
        let mut themes: Vec<Theme> = tones.map(|t| Theme::new(Mode::Dark(t))).into();
        themes.push(Theme::new(Mode::Light));
        // Catppuccin's Frappé and Latte, the default themes
        let family = nex_ext::ThemeFamily::parse(include_str!(
            "../../nex-ext/assets/catppuccin/themes/catppuccin-mauve.json"
        ))
        .unwrap();
        themes.extend(family.themes.iter().map(Theme::from_extension));
        assert!(themes.len() > 9);
        for t in themes {
            let (c, f) = (t.text_selection(), t.ctrl_bg);
            let far = c.r().abs_diff(f.r()) as u32
                + c.g().abs_diff(f.g()) as u32
                + c.b().abs_diff(f.b()) as u32;
            assert!(far >= 70, "{:?}: {c:?} on {f:?}", t.mode);
            assert!(contrast(t.text, c) >= 4.0, "{:?}: text on {c:?}", t.mode);
            let ctx = egui::Context::default();
            t.apply(&ctx);
            let v = ctx.global_style().visuals.clone();
            let rail = slider_rail(&v);
            assert!(
                contrast(rail, v.window_fill) >= 3.0,
                "{:?}: {rail:?}",
                t.mode
            );
        }
    }

    #[test]
    fn tones_shift_the_black_colours() {
        let black = Theme::new(Mode::Dark(Tone::Black));
        assert_eq!(black.bg, rgb(0x202020));
        assert_eq!(black.edge, rgb(0x646464));
        let purple = Theme::new(Mode::Dark(Tone::Purple));
        assert_eq!(purple.bg, rgb(0x302040));
        assert_eq!(purple.edge, rgb(0x90809C + 0x000004));
        assert_eq!(Theme::new(Mode::Light).bg, rgb(0xF0F0F0));
    }

    #[test]
    fn customized_starts_from_a_tone_and_takes_its_pickers() {
        // Reset > Purple gives the purple tone's colours
        let purple = Tone::Purple.colours();
        let t = Theme::new(Mode::Dark(Tone::Customized(purple)));
        let p = Theme::new(Mode::Dark(Tone::Purple));
        assert_eq!(
            (t.bg, t.soft_bg, t.hot_bg, t.edge),
            (p.bg, p.soft_bg, p.hot_bg, p.edge)
        );
        let mut c = Tone::Black.colours();
        c[0] = 0x123456;
        c[5] = 0xABCDEF;
        let t = Theme::new(Mode::Dark(Tone::Customized(c)));
        assert_eq!((t.bg, t.text), (rgb(0x123456), rgb(0xABCDEF)));
        assert!(t.is_dark());
    }

    #[test]
    fn toolbar_buttons_stay_dark_behind_light_icons() {
        let mut themes: Vec<Theme> = [Tone::Black, Tone::Red, Tone::Blue, Tone::Olive]
            .map(|t| Theme::new(Mode::Dark(t)))
            .into();
        for ext in nex_ext::builtin::extensions() {
            let defs = ext.themes.iter().flat_map(|f| &f.themes);
            themes.extend(defs.map(Theme::from_extension).filter(Theme::is_dark));
        }
        assert_eq!(themes.len(), 7);
        for t in themes {
            let (on, hot) = (t.tool_fill(false), t.tool_fill(true));
            // seen on the toolbar, but closer to it than to the icon
            assert!(contrast(on, t.bg) > 1.05, "{t:?}");
            assert!(contrast(hot, t.bg) > contrast(on, t.bg), "{t:?}");
            assert!(contrast(hot, t.bg) < 1.6, "{t:?}");
            assert!(contrast(hot, t.text) >= 4.5, "{t:?}");
        }
    }

    #[test]
    fn only_the_black_theme_has_the_yellow_logo() {
        assert_eq!(Theme::new(Mode::Dark(Tone::Black)).logo(), SIGNAL);
        for tone in [
            Tone::Red,
            Tone::Green,
            Tone::Blue,
            Tone::Purple,
            Tone::Cyan,
            Tone::Olive,
        ] {
            assert_eq!(Theme::new(Mode::Dark(tone)).logo(), Color32::WHITE);
        }
        assert_eq!(Theme::new(Mode::Light).logo(), Color32::BLACK);
    }
}
