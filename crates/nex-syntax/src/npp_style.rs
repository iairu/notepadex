//! The colours of the Notepad++ Style Configurator: `stylers.xml` and the
//! themes of `themes/*.xml`.
//!
//! Notepad++ colours a file with the styles of its language's Scintilla
//! lexer (`<LexerType name="cpp">` and its `WordsStyle`s: "INSTRUCTION
//! WORD", "COMMENT LINE"...). NotepadEX parses with tree-sitter instead, so
//! each capture of the highlight queries (`keyword`, `comment.doc`...) is
//! drawn with the style of the lexer that Notepad++ would use for the same
//! kind of text.

use std::collections::HashMap;

/// `stylers.model.xml`: the default (light) theme of Notepad++.
pub const DEFAULT_THEME: &str = include_str!("../../../resources/npp/stylers.model.xml");
/// `themes/DarkModeDefault.xml`: what Notepad++ switches to in dark mode.
pub const DARK_THEME: &str = include_str!("../../../resources/npp/themes/DarkModeDefault.xml");

/// The colours and font style of one `WordsStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone)]
struct Named {
    /// Upper case, as in the file ("COMMENT LINE").
    name: String,
    /// The Scintilla style number (`styleID`).
    id: Option<u8>,
    style: Style,
}

/// A Notepad++ theme.
#[derive(Debug, Clone, Default)]
pub struct StyleSheet {
    /// Lexer name (`cpp`, `javascript.js`) to its styles in file order.
    lexers: HashMap<String, Vec<Named>>,
    /// Global Styles > Default Style.
    pub default: Option<Style>,
    /// Global Styles by name, upper case ("CURRENT LINE BACKGROUND
    /// COLOUR").
    globals: HashMap<String, Style>,
    /// The attributes of each Global Style, by its upper case name: its
    /// font name and size, and Global override's "force" flags.
    global_attrs: HashMap<String, Vec<(String, String)>>,
}

fn color(s: Option<&str>) -> Option<[u8; 3]> {
    let s = s?.trim();
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn style(n: roxmltree::Node) -> Style {
    let font = n
        .attribute("fontStyle")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    Style {
        fg: color(n.attribute("fgColor")),
        bg: color(n.attribute("bgColor")),
        bold: font & 1 != 0,
        italic: font & 2 != 0,
        underline: font & 4 != 0,
    }
}

impl StyleSheet {
    pub fn parse(xml: &str) -> Result<StyleSheet, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let mut sheet = StyleSheet::default();
        for n in doc.descendants() {
            match n.tag_name().name() {
                "LexerType" => {
                    let Some(name) = n.attribute("name") else {
                        continue;
                    };
                    let styles = n
                        .children()
                        .filter(|c| c.tag_name().name() == "WordsStyle")
                        .filter_map(|c| {
                            Some(Named {
                                name: c.attribute("name")?.trim().to_ascii_uppercase(),
                                id: c.attribute("styleID").and_then(|i| i.trim().parse().ok()),
                                style: style(c),
                            })
                        })
                        .collect();
                    sheet.lexers.insert(name.to_ascii_lowercase(), styles);
                }
                "WidgetStyle" => {
                    if n.attribute("styleID") == Some("32") {
                        sheet.default = Some(style(n));
                    }
                    if let Some(name) = n.attribute("name") {
                        let key = name.trim().to_ascii_uppercase();
                        sheet.global_attrs.insert(
                            key.clone(),
                            n.attributes()
                                .map(|a| (a.name().to_string(), a.value().to_string()))
                                .collect(),
                        );
                        sheet.globals.insert(key, style(n));
                    }
                }
                _ => {}
            }
        }
        if sheet.lexers.is_empty() {
            return Err("no LexerType in the file".into());
        }
        Ok(sheet)
    }

    /// The theme Notepad++ starts with.
    pub fn default_theme() -> StyleSheet {
        StyleSheet::parse(DEFAULT_THEME).expect("stylers.model.xml parses")
    }

    /// The theme of Notepad++'s dark mode.
    pub fn dark_theme() -> StyleSheet {
        StyleSheet::parse(DARK_THEME).expect("DarkModeDefault.xml parses")
    }

    /// A Global Style by name ("Caret colour").
    pub fn global(&self, name: &str) -> Option<Style> {
        self.globals.get(&name.trim().to_ascii_uppercase()).copied()
    }

    /// An attribute of a Global Style as written ("Default Style",
    /// "fontName").
    pub fn global_attr(&self, name: &str, attr: &str) -> Option<&str> {
        self.global_attrs
            .get(&name.trim().to_ascii_uppercase())?
            .iter()
            .find(|(k, _)| k == attr)
            .map(|(_, v)| v.as_str())
    }

    /// The text colours of all languages, each as often as it is used.
    pub fn colors(&self) -> Vec<[u8; 3]> {
        let all = self.lexers.values().flatten();
        all.filter_map(|s| s.style.fg).collect()
    }

    pub fn has_lexer(&self, lexer: &str) -> bool {
        self.lexers.contains_key(&lexer.to_ascii_lowercase())
    }

    /// The style of a `WordsStyle` by its name.
    pub fn named(&self, lexer: &str, name: &str) -> Option<Style> {
        self.lexers
            .get(&lexer.to_ascii_lowercase())?
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .map(|s| s.style)
    }

    /// The style a capture (`keyword.control`) is drawn with in `lexer`'s
    /// colours; languages Notepad++ has no lexer for use C++'s. `None`:
    /// the default text colour.
    pub fn style_for(&self, lexer: &str, capture: &str) -> Option<Style> {
        let lexer = lexer.to_ascii_lowercase();
        let styles = self.lexers.get(&lexer).or_else(|| self.lexers.get("cpp"))?;
        let default = styles.iter().find(|s| s.name == "DEFAULT").map(|s| s.style);
        // a Lexilla lexer's style: `capture|#id`
        let (capture, id) = match capture.split_once("|#") {
            Some((cap, id)) => (cap, id.parse::<u8>().ok()),
            None => (capture, None),
        };
        if let Some(id) = id {
            if let Some(s) = styles.iter().find(|s| s.id == Some(id)) {
                if Some(s.style) == default && s.id != Some(0) {
                    return None;
                }
                return Some(s.style);
            }
        }
        for wish in candidates(capture) {
            let hit = match wish {
                Wish::Exact(name) => styles.iter().find(|s| s.name == *name),
                Wish::Contains(part) => styles.iter().find(|s| s.name.contains(part)),
            };
            if let Some(s) = hit {
                // the lexer's plain text: nothing to draw
                if Some(s.style) == default && s.name != "DEFAULT" {
                    return None;
                }
                return Some(s.style);
            }
        }
        None
    }
}

enum Wish {
    Exact(&'static str),
    Contains(&'static str),
}
use Wish::{Contains, Exact};

/// The Notepad++ style names that fit a capture, best first.
fn candidates(capture: &str) -> &'static [Wish] {
    let has = |part: &str| capture.split('.').any(|p| p == part);
    let first = capture.split('.').next().unwrap_or(capture);
    const COMMENT: &[Wish] = &[
        Exact("COMMENT"),
        Exact("COMMENT LINE"),
        Exact("LINE COMMENT"),
        Exact("BLOCK COMMENT"),
        Exact("COMMENTLINE"),
        Exact("COMMENT BLOCK"),
        Contains("COMMENT"),
    ];
    const DOC_COMMENT: &[Wish] = &[
        Exact("COMMENT DOC"),
        Exact("COMMENT LINE DOC"),
        Exact("BLOCK DOC COMMENT"),
        Exact("LINE DOC COMMENT"),
        Exact("COMMENT"),
        Exact("COMMENT LINE"),
        Exact("LINE COMMENT"),
        Contains("COMMENT"),
    ];
    const STRING: &[Wish] = &[
        Exact("STRING"),
        Exact("DOUBLE QUOTED STRING"),
        Exact("REGULAR STRING"),
        Exact("DOUBLE STRING"),
        Exact("STRING DOUBLE"),
        Exact("STRINGDOUBLE"),
        Exact("SINGLE QUOTED STRING"),
        Exact("SINGLE STRING"),
        Exact("CHARACTER"),
        Exact("VALUE"),
        Contains("STRING"),
    ];
    const CHAR: &[Wish] = &[
        Exact("CHARACTER"),
        Exact("CHAR"),
        Exact("SINGLE QUOTED STRING"),
        Exact("SINGLE STRING"),
        Exact("STRING"),
        Contains("STRING"),
    ];
    const REGEX: &[Wish] = &[
        Exact("REGEX"),
        Exact("REGEXP"),
        Exact("STRING"),
        Contains("STRING"),
    ];
    const ESCAPE: &[Wish] = &[Contains("ESCAPE"), Exact("STRING"), Contains("STRING")];
    const NUMBER: &[Wish] = &[Exact("NUMBER"), Exact("NUMBERS"), Contains("NUMBER")];
    const KEYWORD: &[Wish] = &[
        Exact("INSTRUCTION WORD"),
        Exact("KEYWORD"),
        Exact("KEYWORDS"),
        Exact("KEYWORDS 1"),
        Exact("KEYWORD1"),
        Exact("WORD"),
        Exact("WORDS"),
        Exact("INSTRUCTION"),
        Exact("STATEMENT"),
        Exact("RESERVED WORD"),
        Exact("COMMAND"),
        Exact("TAG"),
        Contains("KEYWORD"),
        Contains("WORD"),
    ];
    const TYPE: &[Wish] = &[
        Exact("TYPE WORD"),
        Exact("KEYWORDS 3"),
        Exact("KEYWORD2"),
        Exact("TYPE"),
        Exact("TYPES"),
        Exact("CLASS NAME"),
        Exact("CLASS"),
        Exact("WORD2"),
        Exact("KEYWORDS 2"),
    ];
    const CONSTANT: &[Wish] = &[
        Exact("CONSTANT"),
        Exact("CONSTANTS"),
        Exact("INSTRUCTION WORD"),
        Exact("KEYWORD"),
        Exact("KEYWORDS 1"),
        Exact("WORD"),
        Contains("KEYWORD"),
    ];
    const PREPROC: &[Wish] = &[
        Exact("PREPROCESSOR"),
        Exact("DIRECTIVE"),
        Exact("PREPROC"),
        Exact("MACRO"),
    ];
    const MACRO: &[Wish] = &[Exact("MACRO"), Exact("PREPROCESSOR"), Exact("FUNCTION")];
    const FUNCTION: &[Wish] = &[
        Exact("FUNCTION"),
        Exact("FUNCTION WORD"),
        Exact("FUNCTION1"),
        Exact("FUNCTIONS"),
        Exact("METHOD"),
    ];
    const OPERATOR: &[Wish] = &[Exact("OPERATOR"), Exact("OPERATORS"), Exact("OPERATOR2")];
    const TAG: &[Wish] = &[
        Exact("TAG"),
        Exact("TAGS"),
        Exact("ELEMENT"),
        Exact("TAG UNKNOWN"),
    ];
    const ATTRIBUTE: &[Wish] = &[
        Exact("ATTRIBUTE"),
        Exact("ATTRIBUTES"),
        Exact("ATTRIBUTE UNKNOWN"),
        Exact("DECORATOR"),
    ];
    const PROPERTY: &[Wish] = &[
        Exact("PROPERTY NAME"),
        Exact("KEY"),
        Exact("PROPERTY"),
        Exact("ATTRIBUTE"),
    ];
    const LABEL: &[Wish] = &[Exact("LABEL"), Exact("LIFETIME")];
    const LIFETIME: &[Wish] = &[Exact("LIFETIME"), Exact("LABEL")];
    const VARIABLE_SPECIAL: &[Wish] = &[Exact("VARIABLE"), Exact("SCALAR"), Exact("GLOBAL")];
    const TITLE: &[Wish] = &[
        Exact("HEADER1"),
        Exact("SECTION"),
        Exact("INSTRUCTION WORD"),
        Contains("KEYWORD"),
    ];
    const LINK: &[Wish] = &[Exact("LINK"), Exact("URL"), Exact("STRING")];
    const ADDED: &[Wish] = &[Exact("ADDED"), Exact("LINE ADDED")];
    const DELETED: &[Wish] = &[Exact("DELETED"), Exact("LINE REMOVED"), Exact("REMOVED")];
    const ERROR: &[Wish] = &[Exact("ERROR"), Exact("LEXICAL ERROR")];
    const NONE: &[Wish] = &[];

    if first == "comment" {
        return if has("doc") { DOC_COMMENT } else { COMMENT };
    }
    if first == "string" || first == "text" && has("literal") {
        if has("regex") || has("regexp") {
            return REGEX;
        }
        if has("escape") || has("special") {
            return ESCAPE;
        }
        return STRING;
    }
    if first == "character" || first == "char" {
        return CHAR;
    }
    if first == "number" || first == "float" || capture.starts_with("constant.numeric") {
        return NUMBER;
    }
    if first == "boolean" || capture.starts_with("constant.builtin") || first == "constant" {
        return CONSTANT;
    }
    if has("preproc")
        || has("directive")
        || first == "preproc"
        || first == "include"
        || first == "define"
    {
        return PREPROC;
    }
    if capture.starts_with("function.macro") || capture.starts_with("macro") {
        return MACRO;
    }
    match first {
        "keyword" | "conditional" | "repeat" | "exception" | "storageclass" | "storage" => KEYWORD,
        "type" | "constructor" | "namespace" | "module" => TYPE,
        "function" | "method" => FUNCTION,
        "operator" => OPERATOR,
        "punctuation" if has("special") => OPERATOR,
        "punctuation" => OPERATOR,
        "tag" => TAG,
        "attribute" => ATTRIBUTE,
        "property" | "field" => PROPERTY,
        "label" => LABEL,
        "lifetime" => LIFETIME,
        "variable" if has("special") || has("builtin") => VARIABLE_SPECIAL,
        "title" | "heading" => TITLE,
        "link_uri" | "link_text" | "link" | "uri" => LINK,
        "diff" if has("plus") => ADDED,
        "diff" if has("minus") => DELETED,
        "added" => ADDED,
        "deleted" | "removed" => DELETED,
        "error" => ERROR,
        _ => NONE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_a_lexer_style_by_its_number() {
        let light = StyleSheet::default_theme();
        let perl = |id: u8| {
            let key = crate::lexers::capture_key("perl", id);
            light.style_for("perl", &key)
        };
        // COMMENT LINE and INSTRUCTION WORD of the Perl lexer
        assert_eq!(perl(2).unwrap().fg, Some([0, 0x80, 0]));
        assert_eq!(perl(5).unwrap().fg, Some([0, 0, 0xFF]));
        // a number the lexer does not have: by the capture's name
        assert_eq!(
            light.style_for("perl", "comment|#200").unwrap().fg,
            Some([0, 0x80, 0])
        );
    }

    #[test]
    fn reads_the_notepad_plus_plus_themes() {
        let light = StyleSheet::default_theme();
        let kw = light.style_for("cpp", "keyword").unwrap();
        assert_eq!(kw.fg, Some([0, 0, 0xFF]), "INSTRUCTION WORD is blue");
        assert!(kw.bold);
        assert_eq!(
            light.style_for("cpp", "comment").unwrap().fg,
            Some([0, 0x80, 0])
        );
        assert_eq!(
            light.style_for("cpp", "comment.doc").unwrap().fg,
            Some([0, 0x80, 0x80])
        );
        assert_eq!(
            light.style_for("cpp", "type.builtin").unwrap().fg,
            Some([0x80, 0, 0xFF])
        );
        assert_eq!(
            light.style_for("rust", "function.macro").unwrap().fg,
            Some([0x7F, 0x7F, 0])
        );
        assert_eq!(light.style_for("rust", "variable"), None);
        // a language without a lexer is drawn like C++
        assert_eq!(light.style_for("markdown", "keyword").unwrap().fg, kw.fg);

        let dark = StyleSheet::dark_theme();
        assert_ne!(dark.style_for("cpp", "keyword"), Some(kw));
        assert!(dark.default.is_some());
    }
}
