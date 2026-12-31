//! Settings > Style Configurator: the styles of a Notepad++ theme
//! (stylers.xml or themes/*.xml, and the themes of Zed extensions),
//! changed live and saved back; and
//! Settings > Import > Import style theme(s).

use crate::app::App;
use crate::dialog::{DialogEvents, DialogState};

pub const DIALOG: &str = "IDD_STYLER_DLG";
const THEMES: &str = "IDC_SWITCH2THEME_COMBO";
const LANGS: &str = "IDC_LANGUAGES_COMBO";
const STYLES: &str = "IDC_STYLES_LIST";
const FG: &str = "#fg";
const BG: &str = "#bg";
const GLOBAL: &str = "Global Styles";

/// langs.model.xml of Notepad++: the default keywords and extensions.
const LANGS_MODEL: &str = include_str!("../../../resources/npp/langs.model.xml");

/// One `WordsStyle` or `WidgetStyle`: its attributes in file order and its
/// text (the user-defined keywords).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StyleNode {
    pub attrs: Vec<(String, String)>,
    pub text: String,
}

impl StyleNode {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v = value,
            None => self.attrs.push((name.to_string(), value)),
        }
    }

    pub fn name(&self) -> &str {
        self.get("name").unwrap_or_default()
    }

    fn font_style(&self) -> u32 {
        self.get("fontStyle")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lexer {
    pub attrs: Vec<(String, String)>,
    pub styles: Vec<StyleNode>,
}

impl Lexer {
    fn get(&self, name: &str) -> &str {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    }

    fn set(&mut self, name: &str, value: String) {
        match self.attrs.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v = value,
            None => self.attrs.push((name.to_string(), value)),
        }
    }
}

/// A theme file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub root_attrs: Vec<(String, String)>,
    pub lexers: Vec<Lexer>,
    pub globals: Vec<StyleNode>,
}

fn attrs(n: roxmltree::Node) -> Vec<(String, String)> {
    n.attributes()
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attr_text(attrs: &[(String, String)]) -> String {
    attrs
        .iter()
        .map(|(k, v)| format!(" {k}=\"{}\"", escape(v)))
        .collect()
}

impl Model {
    pub fn parse(xml: &str) -> Result<Model, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let root = doc.root_element();
        let mut m = Model {
            root_attrs: attrs(root),
            ..Default::default()
        };
        let style = |n: roxmltree::Node| StyleNode {
            attrs: attrs(n),
            text: n.text().unwrap_or_default().to_string(),
        };
        for section in root.children().filter(|n| n.is_element()) {
            match section.tag_name().name() {
                "LexerStyles" => {
                    for l in section.children().filter(|n| n.has_tag_name("LexerType")) {
                        m.lexers.push(Lexer {
                            attrs: attrs(l),
                            styles: l
                                .children()
                                .filter(|n| n.has_tag_name("WordsStyle"))
                                .map(style)
                                .collect(),
                        });
                    }
                }
                "GlobalStyles" => {
                    m.globals = section
                        .children()
                        .filter(|n| n.has_tag_name("WidgetStyle"))
                        .map(style)
                        .collect();
                }
                _ => {}
            }
        }
        Ok(m)
    }

    pub fn write(&self) -> String {
        let mut s = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus{}>\n    <LexerStyles>\n",
            attr_text(&self.root_attrs)
        );
        for l in &self.lexers {
            s += &format!("        <LexerType{}>\n", attr_text(&l.attrs));
            for st in &l.styles {
                if st.text.is_empty() {
                    s += &format!("            <WordsStyle{} />\n", attr_text(&st.attrs));
                } else {
                    s += &format!(
                        "            <WordsStyle{}>{}</WordsStyle>\n",
                        attr_text(&st.attrs),
                        escape(&st.text)
                    );
                }
            }
            s += "        </LexerType>\n";
        }
        s += "    </LexerStyles>\n    <GlobalStyles>\n";
        for st in &self.globals {
            s += &format!("        <WidgetStyle{} />\n", attr_text(&st.attrs));
        }
        s += "    </GlobalStyles>\n</NotepadPlus>\n";
        s
    }
}

/// Default keywords and extensions of a language, from langs.model.xml.
pub fn language_model(lang: &str) -> Option<(String, Vec<(String, String)>)> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    type Table = HashMap<String, (String, Vec<(String, String)>)>;
    static TABLE: OnceLock<Table> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = HashMap::new();
        if let Ok(doc) = roxmltree::Document::parse(LANGS_MODEL) {
            for l in doc.descendants().filter(|n| n.has_tag_name("Language")) {
                let name = l.attribute("name").unwrap_or_default().to_string();
                let ext = l.attribute("ext").unwrap_or_default().to_string();
                let kw = l
                    .children()
                    .filter(|n| n.has_tag_name("Keywords"))
                    .map(|k| {
                        (
                            k.attribute("name").unwrap_or_default().to_string(),
                            k.text().unwrap_or_default().trim().to_string(),
                        )
                    })
                    .collect();
                t.insert(name, (ext, kw));
            }
        }
        t
    });
    table.get(lang).cloned()
}

/// The name, in the theme list, of the theme the app shows now: the
/// extension theme's ("<name> (Zed)") when one is chosen.
fn current_name(app: &App) -> Option<String> {
    match app.extensions.store.theme() {
        Some(def) => Some(crate::zed_theme::npp_name(&def.name)),
        None => app.syntax.npp_theme.clone(),
    }
}

/// The XML of the theme the app shows now.
fn current_xml(app: &App) -> String {
    if let Some(def) = app.extensions.store.theme() {
        return crate::zed_theme::xml(def);
    }
    let all = crate::syntax::themes();
    let name = app.syntax.npp_theme.clone();
    let theme = match &name {
        Some(n) => all.iter().find(|t| &t.name == n),
        None => all.first(),
    };
    let dark = app.theme.is_dark();
    match (theme, &name) {
        (Some(t), Some(_)) => t.xml().unwrap_or_default(),
        _ => crate::syntax::default_theme_xml(dark),
    }
}

/// The open configurator: the theme as it is being changed, and as it was.
#[derive(Default)]
pub struct Styler {
    pub model: Option<Model>,
    original: Option<Model>,
}

pub fn open(app: &mut App) {
    let model = Model::parse(&current_xml(app)).unwrap_or_default();
    app.styler.model = Some(model.clone());
    app.styler.original = Some(model);
    let names: Vec<String> = crate::syntax::themes()
        .into_iter()
        .map(|t| t.name)
        .collect();
    let current = current_name(app)
        .and_then(|n| names.iter().position(|t| *t == n))
        .unwrap_or(0);
    let s = app.dialogs.open_generic(DIALOG);
    *s = DialogState::default();
    let refs: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    s.set_items(THEMES, &refs);
    s.selected.insert(THEMES.into(), current);
    fill_languages(app);
}

/// Opens the Style Configurator on the global style `name` (the "..."
/// buttons of Preferences).
pub fn open_at(app: &mut App, name: &str) {
    open(app);
    let Some(i) = app
        .styler
        .model
        .as_ref()
        .and_then(|m| m.globals.iter().position(|st| st.name() == name))
    else {
        return;
    };
    if let Some(s) = app.dialogs.generic_state(DIALOG) {
        s.selected.insert(STYLES.into(), i);
    }
    fill_styles(app);
}

fn fill_languages(app: &mut App) {
    let Some(model) = &app.styler.model else {
        return;
    };
    let mut langs = vec![GLOBAL.to_string()];
    langs.extend(model.lexers.iter().map(|l| {
        let d = l.get("desc");
        if d.is_empty() {
            l.get("name").to_string()
        } else {
            d.to_string()
        }
    }));
    let Some(s) = app.dialogs.generic_state(DIALOG) else {
        return;
    };
    let refs: Vec<&str> = langs.iter().map(|n| n.as_str()).collect();
    s.set_items(LANGS, &refs);
    s.selected.insert(LANGS.into(), 0);
    s.selected.insert(STYLES.into(), 0);
    fill_styles(app);
}

/// The style list of the chosen language, and the fields of the chosen
/// style.
fn fill_styles(app: &mut App) {
    let Some(s) = app.dialogs.generic_state(DIALOG) else {
        return;
    };
    let lang = s.selected.get(LANGS).copied().unwrap_or(0);
    let style = s.selected.get(STYLES).copied().unwrap_or(0);
    let Some(model) = &app.styler.model else {
        return;
    };
    let (styles, lexer) = if lang == 0 {
        (&model.globals, None)
    } else {
        match model.lexers.get(lang - 1) {
            Some(l) => (&l.styles, Some(l)),
            None => return,
        }
    };
    let names: Vec<String> = styles.iter().map(|st| st.name().to_string()).collect();
    let node = styles.get(style).cloned().unwrap_or_default();
    let lexer_name = lexer.map(|l| l.get("name").to_string()).unwrap_or_default();
    let user_ext = lexer.map(|l| l.get("ext").to_string()).unwrap_or_default();
    let Some(s) = app.dialogs.generic_state(DIALOG) else {
        return;
    };
    let refs: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    s.set_items(STYLES, &refs);
    show_style(s, &node, &lexer_name, &user_ext);
}

const FONT_SIZES: [&str; 17] = [
    "", "5", "6", "7", "8", "9", "10", "11", "12", "14", "16", "18", "20", "22", "24", "26", "28",
];

const FONTS: [&str; 18] = [
    "",
    "Arial",
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "Courier New",
    "DejaVu Sans Mono",
    "Fira Code",
    "JetBrains Mono",
    "Liberation Mono",
    "Lucida Console",
    "Menlo",
    "Monaco",
    "Segoe UI",
    "Source Code Pro",
    "Tahoma",
    "Ubuntu Mono",
    "Verdana",
];

fn show_style(s: &mut DialogState, node: &StyleNode, lexer: &str, user_ext: &str) {
    s.set_text(FG, node.get("fgColor").unwrap_or_default());
    s.set_text(BG, node.get("bgColor").unwrap_or_default());
    s.set_text(
        "#has_fg",
        if node.get("fgColor").is_some() {
            "1"
        } else {
            ""
        },
    );
    s.set_text(
        "#has_bg",
        if node.get("bgColor").is_some() {
            "1"
        } else {
            ""
        },
    );
    let font = node.get("fontName").unwrap_or_default().to_string();
    let mut fonts = crate::font_picker::with_installed(&FONTS, None);
    if !fonts.contains(&font) {
        fonts.push(font.clone());
    }
    let refs: Vec<&str> = fonts.iter().map(|f| f.as_str()).collect();
    s.set_items("IDC_FONT_COMBO", &refs);
    s.selected.insert(
        "IDC_FONT_COMBO".into(),
        fonts.iter().position(|f| *f == font).unwrap_or(0),
    );
    let size = node.get("fontSize").unwrap_or_default().trim().to_string();
    let mut sizes: Vec<String> = FONT_SIZES.iter().map(|f| f.to_string()).collect();
    if !sizes.contains(&size) {
        sizes.push(size.clone());
    }
    let refs: Vec<&str> = sizes.iter().map(|f| f.as_str()).collect();
    s.set_items("IDC_FONTSIZE_COMBO", &refs);
    s.selected.insert(
        "IDC_FONTSIZE_COMBO".into(),
        sizes.iter().position(|f| *f == size).unwrap_or(0),
    );
    let fs = node.font_style();
    s.set_checked("IDC_BOLD_CHECK", fs & 1 != 0);
    s.set_checked("IDC_ITALIC_CHECK", fs & 2 != 0);
    s.set_checked("IDC_UNDERLINE_CHECK", fs & 4 != 0);
    let class = node.get("keywordClass").unwrap_or_default().to_string();
    s.set_text("#keywords", if class.is_empty() { "" } else { "1" });
    let model = language_model(lexer);
    let default_kw = model
        .as_ref()
        .and_then(|(_, kw)| kw.iter().find(|(c, _)| *c == class).map(|(_, k)| k.clone()))
        .unwrap_or_default();
    s.set_text("IDC_DEF_KEYWORDS_EDIT", default_kw);
    s.set_text("IDC_USER_KEYWORDS_EDIT", node.text.clone());
    s.set_text(
        "IDC_DEF_EXT_EDIT",
        model.map(|(e, _)| e).unwrap_or_default(),
    );
    s.set_text("IDC_USER_EXT_EDIT", user_ext);
    s.set_text("#style", node.name());
    s.set_text("#global", if lexer.is_empty() { "1" } else { "" });
    // Global override: which "force ... for all styles" are on
    for (check, attr) in GLOBAL_CHECKS {
        let on = node.get(attr).is_some_and(|v| v == "yes");
        s.set_checked(check, on);
    }
    s.set_text(
        "IDC_STYLEDESCRIPTION_STATIC",
        description(node.name(), lexer.is_empty()),
    );
}

/// The "force ... for all styles" boxes of Global override and the
/// attributes stylers.xml keeps them in.
const GLOBAL_CHECKS: [(&str, &str); 7] = [
    ("IDC_GLOBAL_FG_CHECK", "fgColorOverride"),
    ("IDC_GLOBAL_BG_CHECK", "bgColorOverride"),
    ("IDC_GLOBAL_FONT_CHECK", "fontNameOverride"),
    ("IDC_GLOBAL_FONTSIZE_CHECK", "fontSizeOverride"),
    ("IDC_GLOBAL_BOLD_CHECK", "boldOverride"),
    ("IDC_GLOBAL_ITALIC_CHECK", "italicOverride"),
    ("IDC_GLOBAL_UNDERLINE_CHECK", "underlineOverride"),
];

/// The text above the colour and font groups for some global styles.
fn description(style: &str, global: bool) -> String {
    if !global {
        return String::new();
    }
    match style {
        "Global override" => {
            "Here you can override the colours and the fonts of all the styles of every language."
                .into()
        }
        "Default Style" => {
            "The style of the text that no language styles, and the base of every other style. \
             Preferences > Fonts can set one editor font for every theme, which wins over this one."
                .into()
        }
        "Current line background colour" => {
            "The background of the line the caret is on. It can be turned off in Preferences."
                .into()
        }
        "Edge colour" => "The colour of the vertical edge. Its place is set in Preferences.".into(),
        _ => String::new(),
    }
}

/// Controls hidden for the chosen style, as Notepad++ shows them.
pub fn hidden(s: &DialogState) -> Vec<&'static str> {
    let mut out = Vec::new();
    let global = s.text("#global") == "1";
    let style = s.text("#style");
    if global {
        out.extend([
            "IDC_DEF_EXT_STATIC",
            "IDC_DEF_EXT_EDIT",
            "IDC_PLUSSYMBOL2_STATIC",
            "IDC_USER_EXT_STATIC",
            "IDC_USER_EXT_EDIT",
        ]);
    }
    if global || s.text("#keywords") != "1" {
        out.extend([
            "IDC_DEF_KEYWORDS_STATIC",
            "IDC_DEF_KEYWORDS_EDIT",
            "IDC_PLUSSYMBOL_STATIC",
            "IDC_USER_KEYWORDS_STATIC",
            "IDC_USER_KEYWORDS_EDIT",
        ]);
    }
    if !(global && style == "Global override") {
        out.extend(GLOBAL_CHECKS.iter().map(|(c, _)| *c));
        out.push("IDC_GLOBAL_WHATISGLOBALOVERRIDE_LINK");
    }
    if !(global && matches!(style, "Current line background colour" | "Edge colour")) {
        out.push("IDC_GLOBAL_GOTOSETTINGS_LINK");
    }
    if s.text("#has_fg").is_empty() {
        out.extend(["IDC_FG_STATIC", FG]);
    }
    if s.text("#has_bg").is_empty() {
        out.extend(["IDC_BG_STATIC", BG]);
    }
    out
}

/// The template with the two colour pickers Notepad++ makes at run time.
pub fn template() -> &'static nex_rc::Dialog {
    static T: std::sync::OnceLock<nex_rc::Dialog> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut d = crate::resources::dialog(DIALOG).clone();
        // right of their labels
        let at = |label: &str, y: i32| {
            d.control(label)
                .map(|c| (c.x + c.w + 2, c.y + c.h / 2 - 7))
                .unwrap_or((266, y))
        };
        let fg = at("IDC_FG_STATIC", 69);
        let bg = at("IDC_BG_STATIC", 96);
        let picker = |name: &str, (x, y): (i32, i32)| nex_rc::Control {
            kind: nex_rc::ControlKind::Custom,
            class: "ColourPicker".into(),
            text: String::new(),
            id_name: name.into(),
            id: 0,
            x,
            y,
            w: 25,
            h: 14,
            styles: Vec::new(),
            not_styles: Vec::new(),
            ex_styles: Vec::new(),
        };
        d.controls.push(picker(FG, fg));
        d.controls.push(picker(BG, bg));
        // the two links are clickable
        for c in &mut d.controls {
            if c.id_name.ends_with("_LINK") {
                c.kind = nex_rc::ControlKind::Custom;
                c.class = "SysLink".into();
            }
        }
        d
    })
}

/// The style being edited.
fn node_mut<'a>(app: &'a mut App, s: &DialogState) -> Option<&'a mut StyleNode> {
    let lang = s.selected.get(LANGS).copied().unwrap_or(0);
    let style = s.selected.get(STYLES).copied().unwrap_or(0);
    let model = app.styler.model.as_mut()?;
    if lang == 0 {
        model.globals.get_mut(style)
    } else {
        model.lexers.get_mut(lang - 1)?.styles.get_mut(style)
    }
}

/// Shows the theme as it is now in the editor.
fn preview(app: &mut App) {
    if let Some(m) = &app.styler.model {
        app.syntax.set_preview(Some(m.write()));
    }
}

pub fn handle(app: &mut App, ctx: &egui::Context, s: &mut DialogState, ev: &DialogEvents) -> bool {
    let changed = ev.changed.as_deref();
    match changed {
        Some(THEMES) => {
            // another theme: it applies at once, as in Notepad++
            let i = s.selected.get(THEMES).copied().unwrap_or(0);
            crate::syntax::run_command(app, ctx, crate::syntax::CMD_THEME + i as i32);
            app.syntax.set_preview(None);
            let model = Model::parse(&current_xml(app)).unwrap_or_default();
            app.styler.model = Some(model.clone());
            app.styler.original = Some(model);
            sync_back(app, s, true);
            return false;
        }
        Some(LANGS) => {
            s.selected.insert(STYLES.into(), 0);
            sync_back(app, s, false);
            return false;
        }
        Some(STYLES) => {
            sync_back(app, s, false);
            return false;
        }
        _ => {}
    }
    let mut edited = false;
    if let Some(k) = changed {
        let font_style = (s.checked("IDC_BOLD_CHECK") as u32)
            | (s.checked("IDC_ITALIC_CHECK") as u32) << 1
            | (s.checked("IDC_UNDERLINE_CHECK") as u32) << 2;
        let pick = |key: &str| {
            let i = s.selected.get(key).copied().unwrap_or(0);
            s.items
                .get(key)
                .and_then(|v| v.get(i))
                .cloned()
                .unwrap_or_default()
        };
        let font = pick("IDC_FONT_COMBO");
        let size = pick("IDC_FONTSIZE_COMBO");
        let lang = s.selected.get(LANGS).copied().unwrap_or(0);
        if let Some(node) = node_mut(app, s) {
            edited = true;
            match k {
                FG => node.set("fgColor", s.text(FG)),
                BG => node.set("bgColor", s.text(BG)),
                "IDC_BOLD_CHECK" | "IDC_ITALIC_CHECK" | "IDC_UNDERLINE_CHECK" => {
                    node.set("fontStyle", font_style.to_string())
                }
                "IDC_FONT_COMBO" => node.set("fontName", font),
                "IDC_FONTSIZE_COMBO" => node.set("fontSize", size),
                "IDC_USER_KEYWORDS_EDIT" => node.text = s.text(k).to_string(),
                _ => {
                    if let Some((_, attr)) = GLOBAL_CHECKS.iter().find(|(c, _)| *c == k) {
                        node.set(attr, if s.checked(k) { "yes" } else { "no" });
                    } else {
                        edited = false;
                    }
                }
            }
        }
        if k == "IDC_USER_EXT_EDIT" && lang > 0 {
            if let Some(l) = app
                .styler
                .model
                .as_mut()
                .and_then(|m| m.lexers.get_mut(lang - 1))
            {
                l.set("ext", s.text(k).trim().to_string());
                edited = true;
            }
        }
    }
    if edited {
        preview(app);
    }
    match ev.clicked.as_deref() {
        Some("IDC_SAVECLOSE_BUTTON") => {
            if !save(app, ctx) {
                // it stays open, with the changes in it
                return false;
            }
            app.dialogs.close_generic(DIALOG);
            return true;
        }
        Some("IDCANCEL") => {
            app.syntax.set_preview(None);
            app.styler.model = None;
        }
        Some("IDC_GLOBAL_WHATISGLOBALOVERRIDE_LINK") => app.dialogs.message(
            "What is Global override?",
            "Global override applies the colours, font, size, bold, italic and underline \
             of this style to every style of every language, for each of the boxes that \
             is ticked. With all of them off, Global override changes nothing.",
        ),
        Some("IDC_GLOBAL_GOTOSETTINGS_LINK") => {
            let page = if s.text("#style") == "Edge colour" {
                "Margins/Border/Edge"
            } else {
                "Editing 1"
            };
            if let Some(i) = crate::dialogs::PREFERENCE_PAGES
                .iter()
                .position(|(t, _)| *t == page)
            {
                let now = ctx.input(|i| i.time);
                app.dialogs.open_preference(i, None, now);
            }
        }
        _ => {}
    }
    false
}

/// After a change of language or style: the fields of the style chosen.
fn sync_back(app: &mut App, s: &mut DialogState, languages: bool) {
    let keep = (
        s.selected.get(THEMES).copied(),
        s.selected.get(LANGS).copied(),
        s.selected.get(STYLES).copied(),
    );
    if let Some(slot) = app.dialogs.generic_state(DIALOG) {
        *slot = s.clone();
    }
    if languages {
        fill_languages(app);
    } else {
        fill_styles(app);
    }
    if let Some(slot) = app.dialogs.generic_state(DIALOG) {
        let mut fresh = std::mem::take(slot);
        if let Some(t) = keep.0 {
            fresh.selected.insert(THEMES.into(), t);
        }
        if !languages {
            if let Some(l) = keep.1 {
                fresh.selected.insert(LANGS.into(), l);
            }
            if let Some(st) = keep.2 {
                fresh.selected.insert(STYLES.into(), st);
            }
        }
        *s = fresh;
    }
}

/// Where a theme's changes are kept: stylers.xml for the default theme,
/// themes/<name>.xml for the others ("<name> (Zed).xml" for a Zed
/// theme).
fn file_of(app: &App) -> String {
    if let Some(def) = app.extensions.store.theme() {
        return crate::zed_theme::file_name(&def.name);
    }
    match &app.syntax.npp_theme {
        Some(name) => format!("themes/{name}.xml"),
        None if app.theme.is_dark() => "themes/DarkModeDefault.xml".into(),
        None => "stylers.xml".into(),
    }
}

/// Whether the changes are saved, or there were none.
fn save(app: &mut App, ctx: &egui::Context) -> bool {
    let Some(model) = app.styler.model.take() else {
        return true;
    };
    if Some(&model) != app.styler.original.as_ref() {
        let file = file_of(app);
        if let Err(e) = crate::app::write_config(&file, &model.write()) {
            app.styler.model = Some(model);
            app.dialogs.message(
                "Style Configurator",
                format!("{file} could not be saved.\n{e}"),
            );
            return false;
        }
        app.notify(ctx, crate::said!("Saved {file}"));
    }
    app.syntax.set_preview(None);
    app.syntax.reload();
    true
}

/// Settings > Import > Import style theme(s)...
pub fn import_themes(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(files) = rfd::FileDialog::new()
            .set_title("Import style theme(s)")
            .add_filter("NotepadEX theme", &["xml"])
            .pick_files()
        else {
            return;
        };
        let mut done = Vec::new();
        let mut failed = Vec::new();
        for f in files {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let ok = std::fs::read_to_string(&f)
                .map_err(|e| e.to_string())
                .and_then(|xml| {
                    nex_syntax::StyleSheet::parse(&xml)?;
                    crate::app::write_config(&format!("themes/{name}"), &xml)
                        .map_err(|e| e.to_string())
                });
            match ok {
                Ok(()) => done.push(name),
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        let mut text = String::new();
        if !done.is_empty() {
            text += &format!(
                "Imported:\n{}\n\nThe themes are in Settings > Style Configurator > Select theme.",
                done.join("\n")
            );
        }
        if !failed.is_empty() {
            text += &crate::said!("\n\nNot imported:\n{}", failed.join("\n"));
        }
        app.dialogs.message("Import style theme(s)", text.trim());
        let _ = ctx;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        app.dialogs.message(
            "Import style theme(s)",
            "Themes are imported in the desktop app; the web app has the default themes.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_round_trip() {
        let xml = nex_syntax::npp_style::DEFAULT_THEME;
        let m = Model::parse(xml).unwrap();
        assert!(m.lexers.len() > 50);
        assert!(m.globals.iter().any(|g| g.name() == "Global override"));
        let again = Model::parse(&m.write()).unwrap();
        assert_eq!(again, m);
        // the written theme reads as a style sheet
        assert!(nex_syntax::StyleSheet::parse(&m.write()).is_ok());
    }

    #[test]
    fn default_keywords() {
        let (ext, kw) = language_model("cpp").unwrap();
        assert!(ext.contains("cpp"));
        assert!(kw
            .iter()
            .any(|(c, k)| c == "instre1" && k.contains("while")));
    }
}
