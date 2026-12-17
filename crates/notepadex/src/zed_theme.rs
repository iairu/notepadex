//! Zed extension themes as Notepad++ themes: each theme of an installed
//! and enabled zedex extension is listed in Settings > Style Configurator
//! as "<name> (Zed)". Its styles are those of stylers.xml (light themes)
//! or DarkModeDefault (dark themes), coloured with the Zed theme's
//! editor and syntax colours; the Style Configurator's changes are kept in
//! `themes/<name> (Zed).xml`, as for the other themes.

use crate::styler::{Model, StyleNode};
use nex_ext::{Appearance, Rgba, ThemeDef};
use std::sync::RwLock;

/// What follows a Zed theme's name in the theme list.
pub const SUFFIX: &str = " (Zed)";

/// The themes of the enabled extensions, as the last sync found them.
static INSTALLED: RwLock<Vec<ThemeDef>> = RwLock::new(Vec::new());

/// Remembers the themes of the enabled extensions.
pub fn set_installed(store: &nex_ext::Store) {
    let defs: Vec<ThemeDef> = store
        .themes()
        .into_iter()
        .map(|(_, _, t)| t.clone())
        .collect();
    if let Ok(mut slot) = INSTALLED.write() {
        *slot = defs;
    }
}

/// The themes of the enabled extensions.
pub fn installed() -> Vec<ThemeDef> {
    INSTALLED.read().map(|v| v.clone()).unwrap_or_default()
}

/// The name a Zed theme has in the Style Configurator, which is also the
/// name of the file its changes are saved in: characters a file name
/// cannot hold become `_`.
pub fn npp_name(theme: &str) -> String {
    let clean: String = theme
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    format!("{}{SUFFIX}", clean.trim())
}

/// The settings file the Style Configurator saves a Zed theme's changes in.
pub fn file_name(theme: &str) -> String {
    format!("themes/{}.xml", npp_name(theme))
}

/// Whether the Style Configurator saved changes to a Zed theme.
pub fn customized(theme: &str) -> bool {
    crate::app::read_config(&file_name(theme)).is_some()
}

/// The theme's XML, with the Style Configurator's changes when there are.
pub fn xml(def: &ThemeDef) -> String {
    crate::app::read_config(&file_name(&def.name)).unwrap_or_else(|| to_xml(def))
}

fn hex(c: Rgba) -> String {
    format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// The Zed syntax captures that colour a Notepad++ style, best first,
/// from its name ("COMMENT LINE", "INSTRUCTION WORD"...). Empty: the
/// editor's text colour.
fn captures(style: &str) -> &'static [&'static str] {
    let s = style.to_ascii_uppercase();
    let has = |p: &str| s.contains(p);
    if has("COMMENT") {
        return if has("DOC") {
            &["comment.doc", "comment"]
        } else {
            &["comment"]
        };
    }
    if has("REGEX") {
        return &["string.regex", "string"];
    }
    if has("ESCAPE") {
        return &["string.escape", "string.special", "string"];
    }
    if has("STRING") || has("CHARACTER") || has("CHAR ") || s == "CHAR" || s == "VALUE" {
        return &["string"];
    }
    if has("NUMBER") || has("NUMERIC") {
        return &["number", "constant"];
    }
    if has("PREPROC") || has("DIRECTIVE") || has("MACRO") || has("PRAGMA") {
        return &["preproc", "keyword"];
    }
    if has("OPERATOR") {
        return &["operator", "punctuation"];
    }
    if has("FUNCTION") || has("METHOD") {
        return &["function"];
    }
    if has("TYPE")
        || has("CLASS")
        || matches!(
            s.as_str(),
            "KEYWORD2" | "WORD2" | "KEYWORDS 2" | "KEYWORDS 3"
        )
    {
        return &["type"];
    }
    if has("ATTRIBUTE") || has("DECORATOR") || has("ANNOTATION") {
        return &["attribute", "property"];
    }
    if has("TAG") || has("ELEMENT") {
        return &["tag", "keyword"];
    }
    if has("PROPERTY") || s == "KEY" || has("FIELD") {
        return &["property"];
    }
    if has("LABEL") || has("LIFETIME") {
        return &["label", "keyword"];
    }
    if has("CONSTANT") || has("BOOLEAN") {
        return &["constant", "boolean"];
    }
    if has("VARIABLE") || has("SCALAR") || has("IDENTIFIER") && has("SPECIAL") {
        return &["variable.special", "variable"];
    }
    if has("HEADER") || has("HEADING") || has("TITLE") || has("SECTION") {
        return &["title", "keyword"];
    }
    if has("URL") || has("LINK") || has("URI") {
        return &["link_uri", "link_text", "string"];
    }
    if has("EMPHASIS") || has("BOLD") || has("ITALIC") || has("STRONG") {
        return &["emphasis.strong", "emphasis"];
    }
    if has("KEYWORD")
        || has("WORD")
        || has("INSTRUCTION")
        || has("STATEMENT")
        || has("RESERVED")
        || has("COMMAND")
    {
        return &["keyword"];
    }
    if has("PUNCTUATION") || has("DELIMITER") || has("BRACKET") {
        return &["punctuation"];
    }
    &[]
}

/// Style keys (not syntax captures) for the styles that name a state:
/// errors and diff lines.
fn state_keys(style: &str) -> &'static [&'static str] {
    let s = style.to_ascii_uppercase();
    if s.contains("ERROR") {
        &["error"]
    } else if s.contains("ADDED") || s.contains("INSERTED") {
        &["created", "version_control.added"]
    } else if s.contains("DELETED") || s.contains("REMOVED") {
        &["deleted", "version_control.deleted"]
    } else if s.contains("CHANGED") || s.contains("MODIFIED") {
        &["modified", "version_control.modified"]
    } else {
        &[]
    }
}

/// The Notepad++ theme of a Zed theme.
pub fn to_xml(def: &ThemeDef) -> String {
    to_model(def).write()
}

pub fn to_model(def: &ThemeDef) -> Model {
    let dark = def.appearance == Appearance::Dark;
    let template = if dark {
        nex_syntax::npp_style::DARK_THEME
    } else {
        nex_syntax::npp_style::DEFAULT_THEME
    };
    let mut model = Model::parse(template).unwrap_or_default();
    let base = if dark {
        Rgba::rgb(0x1e, 0x1e, 0x1e)
    } else {
        Rgba::rgb(0xff, 0xff, 0xff)
    };
    let style = |keys: &[&str]| keys.iter().find_map(|k| def.style.get(*k)).copied();
    let ground = style(&["editor.background", "background"])
        .map(|c| c.over(base))
        .unwrap_or(base);
    let over = |c: Rgba| c.over(ground);
    let pick = |keys: &[&str]| style(keys).map(over);
    let fg = pick(&["editor.foreground", "text"]).unwrap_or(if dark {
        Rgba::rgb(0xdc, 0xdc, 0xdc)
    } else {
        Rgba::rgb(0, 0, 0)
    });
    let syntax = |caps: &[&str]| caps.iter().find_map(|c| def.syntax_color(c)).map(over);
    let gutter = pick(&["editor.gutter.background", "editor.background"]).unwrap_or(ground);
    let line_no = pick(&["editor.line_number", "text.muted"]).unwrap_or(fg.mix(ground, 0.5));
    let accent = pick(&["text.accent", "icon.accent", "border.focused"]).unwrap_or(fg);
    let muted = pick(&["text.muted"]).unwrap_or(fg.mix(ground, 0.4));
    let selection = def
        .selection
        .map(over)
        .or_else(|| pick(&["element.selected"]))
        .unwrap_or(fg.mix(ground, 0.75));
    let search = pick(&["search.match_background"]).unwrap_or(accent.mix(ground, 0.6));

    // the languages: every style on the editor's background
    for lexer in &mut model.lexers {
        for st in &mut lexer.styles {
            let name = st.name().to_string();
            let color = syntax(captures(&name))
                .or_else(|| pick(state_keys(&name)))
                .unwrap_or(fg);
            st.set("fgColor", hex(color));
            st.set("bgColor", hex(ground));
        }
    }

    let set = |st: &mut StyleNode, attr: &str, c: Option<Rgba>| {
        if let Some(c) = c {
            st.set(attr, hex(c));
        }
    };
    for st in &mut model.globals {
        let name = st.name().to_string();
        // the editor keeps its built-in font until one is picked here
        if matches!(name.as_str(), "Default Style" | "Global override") {
            st.set("fontName", "");
            st.set("fontSize", "");
        }
        let (f, b): (Option<Rgba>, Option<Rgba>) = match name.as_str() {
            "Default Style" | "Global override" => (Some(fg), Some(ground)),
            "Indent guideline style" => (
                pick(&["editor.indent_guide", "editor.invisible"]).or(Some(muted)),
                Some(ground),
            ),
            "Brace highlight style" => (Some(accent), Some(ground)),
            "Bad brace colour" => (pick(&["error"]), Some(ground)),
            "Current line background colour" => (
                None,
                pick(&[
                    "editor.active_line.background",
                    "editor.highlighted_line.background",
                ]),
            ),
            "Selected text colour" => (Some(fg), Some(selection)),
            "Caret colour" => (def.cursor.map(over).or(Some(accent)), None),
            "Edge colour" => (
                pick(&["editor.wrap_guide", "editor.active_wrap_guide", "border"]),
                None,
            ),
            "Line number margin" => (Some(line_no), Some(gutter)),
            "Bookmark margin" | "Change History margin" => (None, Some(gutter)),
            "Fold" => (Some(line_no), Some(gutter)),
            "Fold active" => (pick(&["editor.active_line_number"]).or(Some(accent)), None),
            "Fold margin" => (Some(gutter), Some(gutter)),
            "White space symbol" | "Non-printing characters custom color" | "EOL custom color" => (
                pick(&["editor.invisible", "editor.indent_guide"]).or(Some(muted)),
                None,
            ),
            "Smart Highlighting" => (
                None,
                pick(&["editor.document_highlight.read_background"]).or(Some(search)),
            ),
            "Find Mark Style" | "Incremental highlight all" => (None, Some(search)),
            "Tags match highlighting" => (
                None,
                pick(&["editor.document_highlight.write_background"]).or(Some(search)),
            ),
            "Change History modified" => {
                let c = pick(&["version_control.modified", "modified"]);
                (c, c)
            }
            "Change History saved" | "Change History revert origin" => {
                let c = pick(&["version_control.added", "created"]);
                (c, c)
            }
            "URL hovered" => (pick(&["link_text.hover", "text.accent"]), None),
            "Active tab focused indicator" | "Active tab unfocused indicator" => {
                (Some(accent), None)
            }
            "Active tab text" => (pick(&["text"]).or(Some(fg)), None),
            "Inactive tabs" => (
                Some(muted),
                pick(&["tab.inactive_background", "tab_bar.background"]),
            ),
            _ => (None, None),
        };
        // only the colours the style already has, as Notepad++ reads them
        if st.get("fgColor").is_some() {
            set(st, "fgColor", f);
        }
        if st.get("bgColor").is_some() {
            set(st, "bgColor", b);
        }
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family() -> nex_ext::ThemeFamily {
        nex_ext::ThemeFamily::parse(
            r##"{
  "name": "Fam", "author": "Me",
  "themes": [{
    "name": "Fam: Dark", "appearance": "dark",
    "style": {
      "editor.background": "#101010ff",
      "editor.foreground": "#eeeeeeff",
      "editor.line_number": "#777777ff",
      "players": [{"cursor": "#ff00ffff", "selection": "#ff00ff3d"}],
      "syntax": {
        "keyword": {"color": "#00ff00ff"},
        "comment": {"color": "#808080ff"},
        "string": {"color": "#ffff00ff"}
      }
    }
  }]
}"##,
        )
        .unwrap()
    }

    #[test]
    fn colours_a_notepad_plus_plus_theme() {
        let def = &family().themes[0];
        let model = to_model(def);
        let global = |n: &str| model.globals.iter().find(|g| g.name() == n).unwrap();
        assert_eq!(global("Default Style").get("bgColor"), Some("101010"));
        assert_eq!(global("Default Style").get("fgColor"), Some("EEEEEE"));
        assert_eq!(global("Caret colour").get("fgColor"), Some("FF00FF"));
        assert_eq!(global("Line number margin").get("fgColor"), Some("777777"));
        let cpp = model
            .lexers
            .iter()
            .find(|l| l.attrs.iter().any(|(k, v)| k == "name" && v == "cpp"))
            .unwrap();
        let style = |n: &str| cpp.styles.iter().find(|s| s.name() == n).unwrap();
        assert_eq!(style("INSTRUCTION WORD").get("fgColor"), Some("00FF00"));
        assert_eq!(style("COMMENT").get("fgColor"), Some("808080"));
        assert_eq!(style("STRING").get("fgColor"), Some("FFFF00"));
        assert_eq!(style("DEFAULT").get("fgColor"), Some("EEEEEE"));
        assert_eq!(style("DEFAULT").get("bgColor"), Some("101010"));
        // what is written reads back as a style sheet
        let sheet = nex_syntax::StyleSheet::parse(&model.write()).unwrap();
        assert_eq!(
            sheet.style_for("cpp", "keyword").and_then(|s| s.fg),
            Some([0, 255, 0])
        );
    }

    #[test]
    fn names_fit_a_file() {
        assert_eq!(npp_name("Fam: Dark"), "Fam_ Dark (Zed)");
        assert_eq!(file_name("A/B"), "themes/A_B (Zed).xml");
    }
}
