//! The function lists of Function Completion and the Function Parameters
//! Hint: Notepad++'s `autoCompletion/*.xml`, one file for each language
//! with its keywords, its functions and their parameters.
//!
//! A list is read from the `autoCompletion` folder of NotepadEX's settings
//! first (`<language>.xml`, or the name of a user-defined language), then
//! from the copies NotepadEX is built with (`resources/npp/APIs`). The
//! keywords of langs.model.xml complete it.

use nex_core::{LangType, Language};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

/// Columns and lines of a description in the hint.
const DESCRIPTION_COLUMNS: usize = 90;
const DESCRIPTION_LINES: usize = 8;

/// One way to call a function, as the hint shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Signature {
    /// `int abs(int i)`, then its description on the next lines.
    pub text: String,
    /// The parameters, as char ranges of `text`.
    pub params: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Name {
    pub name: String,
    pub function: bool,
    pub signatures: Vec<Signature>,
}

/// What a language offers, sorted by name.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiList {
    pub names: Vec<Name>,
    pub ignore_case: bool,
    /// Around and between the parameters of a call.
    pub start: char,
    pub stop: char,
    pub separator: char,
    /// Ends a statement: no call goes on after it.
    pub terminal: char,
    /// Characters of a function's name besides letters, digits and `_`.
    pub word_chars: String,
}

impl Default for ApiList {
    fn default() -> Self {
        ApiList {
            names: Vec::new(),
            ignore_case: true,
            start: '(',
            stop: ')',
            separator: ',',
            terminal: ';',
            word_chars: String::new(),
        }
    }
}

impl ApiList {
    pub fn parse(xml: &str) -> Option<ApiList> {
        let doc = roxmltree::Document::parse(xml).ok()?;
        let auto = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name("AutoComplete"))?;
        let mut list = ApiList::default();
        if let Some(env) = auto.children().find(|n| n.has_tag_name("Environment")) {
            let first = |name: &str, default: char| {
                env.attribute(name)
                    .and_then(|v| v.chars().next())
                    .unwrap_or(default)
            };
            list.ignore_case = env.attribute("ignoreCase") != Some("no");
            list.start = first("startFunc", '(');
            list.stop = first("stopFunc", ')');
            list.separator = first("paramSeparator", ',');
            list.terminal = first("terminal", ';');
            list.word_chars = env
                .attribute("additionalWordChar")
                .unwrap_or_default()
                .to_string();
        }
        for word in auto.children().filter(|n| n.has_tag_name("KeyWord")) {
            let name = word.attribute("name").unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let function = word.attribute("func") == Some("yes");
            let signatures = word
                .children()
                .filter(|n| function && n.has_tag_name("Overload"))
                .map(|o| list.signature(name, o))
                .collect();
            list.names.push(Name {
                name: name.to_string(),
                function,
                signatures,
            });
        }
        list.sort();
        Some(list)
    }

    fn signature(&self, name: &str, overload: roxmltree::Node) -> Signature {
        let params: Vec<&str> = overload
            .children()
            .filter(|n| n.has_tag_name("Param"))
            .filter_map(|n| n.attribute("name"))
            .collect();
        // (some descriptions are escaped twice)
        let description = overload
            .attribute("descr")
            .unwrap_or_default()
            .replace("&#x0a;", "\n");
        let mut description = description.trim();
        // Python's functions have their parameters in the description only
        let first = description.lines().next().unwrap_or_default();
        let described = params.is_empty() && first.contains(&format!("{name}{}", self.start));
        let mut out = if described {
            description = description[first.len()..].trim_start();
            let text = first.trim_end().to_string();
            let params = parameters(&text, self.start, self.stop, self.separator);
            Signature { text, params }
        } else {
            let mut text = String::new();
            let returns = overload.attribute("retVal").unwrap_or_default().trim();
            if !returns.is_empty() {
                text = format!("{returns} ");
            }
            text.push_str(name);
            text.push(self.start);
            let mut ranges = Vec::new();
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    text.push(self.separator);
                    text.push(' ');
                }
                let from = text.chars().count();
                text.push_str(p);
                ranges.push((from, from + p.chars().count()));
            }
            text.push(self.stop);
            Signature {
                text,
                params: ranges,
            }
        };
        if !description.is_empty() {
            out.text.push('\n');
            out.text.push_str(&wrapped(description));
        }
        out
    }

    /// By name; of the entries with the same name one stays, the function.
    fn sort(&mut self) {
        self.names
            .sort_by_cached_key(|n| (n.name.to_lowercase(), n.name.clone(), !n.function));
        self.names.dedup_by(|b, a| a.name == b.name);
    }

    /// Adds the language's keywords the list lacks.
    fn add_keywords(&mut self, keywords: impl Iterator<Item = String>) {
        let ignore_case = self.ignore_case;
        let key = |s: &str| {
            if ignore_case {
                s.to_lowercase()
            } else {
                s.to_string()
            }
        };
        let mut known: HashSet<String> = self.names.iter().map(|n| key(&n.name)).collect();
        for name in keywords {
            if known.insert(key(&name)) {
                self.names.push(Name {
                    name,
                    ..Default::default()
                });
            }
        }
        self.sort();
    }

    /// The signatures of function `name`.
    pub fn signatures(&self, name: &str) -> &[Signature] {
        let same = |n: &&Name| {
            n.function
                && (n.name == name || (self.ignore_case && n.name.eq_ignore_ascii_case(name)))
        };
        self.names.iter().find(same).map_or(&[], |n| &n.signatures)
    }

    /// Whether functions are listed with what they belong to
    /// (`string.format`).
    pub fn qualified(&self) -> bool {
        self.names
            .iter()
            .any(|n| n.function && n.name.contains(|c| self.word_chars.contains(c)))
    }
}

/// The parameters in `text`, as char ranges: what is between the
/// separators inside its first brackets.
pub fn parameters(text: &str, start: char, stop: char, separator: char) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let Some(open) = chars.iter().position(|c| *c == start) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push = |mut a: usize, mut b: usize| {
        while a < b && chars[a].is_whitespace() {
            a += 1;
        }
        while b > a && chars[b - 1].is_whitespace() {
            b -= 1;
        }
        if a < b {
            out.push((a, b));
        }
    };
    let mut depth = 0usize;
    let mut from = open + 1;
    for i in open + 1..chars.len() {
        let c = chars[i];
        // `->` and `=>` close nothing
        let arrow = c == '>' && matches!(chars[i - 1], '-' | '=');
        if c == stop && depth == 0 {
            push(from, i);
            return out;
        } else if c == separator && depth == 0 {
            push(from, i);
            from = i + 1;
        } else if matches!(c, '(' | '{' | '<') {
            depth += 1;
        } else if matches!(c, ')' | '}' | '>') && !arrow {
            depth = depth.saturating_sub(1);
        }
    }
    push(from, chars.len());
    out
}

fn wrapped(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let long = line.chars().count() + word.chars().count() >= DESCRIPTION_COLUMNS;
            if long && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    if lines.len() > DESCRIPTION_LINES {
        lines.truncate(DESCRIPTION_LINES);
        lines.push("\u{2026}".to_string());
    }
    lines.join("\n")
}

/// The file of a language's list, without its extension.
fn file_name(language: &Language) -> &'static str {
    match language.lang_type {
        LangType::USER | LangType::EXTERNAL => language.short_name,
        LangType::JAVASCRIPT => "javascript",
        LangType::COFFEESCRIPT => "coffee",
        _ => language.name,
    }
}

fn embedded(name: &str) -> Option<String> {
    let (_, packed) = crate::resources::API_LISTS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))?;
    String::from_utf8(miniz_oxide::inflate::decompress_to_vec(packed()).ok()?).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn users(name: &str) -> Option<ApiList> {
    // the name of a user-defined language can be anything
    if name.contains(['/', '\\']) {
        return None;
    }
    let dir = crate::app::config_dir().join("autoCompletion");
    let xml = std::fs::read_to_string(dir.join(format!("{name}.xml"))).ok()?;
    ApiList::parse(&xml)
}

#[cfg(target_arch = "wasm32")]
fn users(_name: &str) -> Option<ApiList> {
    None
}

fn load(language: &Language) -> ApiList {
    let name = file_name(language);
    let mut list = users(name)
        .or_else(|| ApiList::parse(&embedded(name)?))
        .unwrap_or_default();
    let model = crate::styler::language_model(language.name);
    let keywords = model.into_iter().flat_map(|(_, lists)| lists);
    list.add_keywords(keywords.flat_map(|(_, words)| {
        let words: Vec<String> = words.split_whitespace().map(String::from).collect();
        words
    }));
    list
}

/// The list of a language, read once.
pub fn of(language: &Language) -> Arc<ApiList> {
    static LOADED: OnceLock<Mutex<HashMap<String, Arc<ApiList>>>> = OnceLock::new();
    let mut loaded = LOADED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    loaded
        .entry(language.name.to_string())
        .or_insert_with(|| Arc::new(load(language)))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(name: &str) -> Arc<ApiList> {
        let language = nex_core::lang::LANGUAGES.iter().find(|l| l.name == name);
        of(language.unwrap())
    }

    fn param(s: &Signature, i: usize) -> String {
        let (a, b) = s.params[i];
        s.text.chars().skip(a).take(b - a).collect()
    }

    /// Every shipped list is read, and belongs to a language.
    #[test]
    fn shipped_lists() {
        assert_eq!(crate::resources::API_LISTS.len(), 34);
        for (name, _) in crate::resources::API_LISTS {
            let api = ApiList::parse(&embedded(name).unwrap()).expect(name);
            assert!(!api.names.is_empty(), "{name}");
            assert!(
                nex_core::lang::LANGUAGES
                    .iter()
                    .any(|l| file_name(l).eq_ignore_ascii_case(name)),
                "{name}: no language"
            );
        }
    }

    #[test]
    fn functions_and_parameters() {
        let c = list("c");
        let access = c.signatures("access");
        assert_eq!(access[0].text, "int access(const char *path, int amode)");
        assert_eq!(param(&access[0], 1), "int amode");
        assert!(c.signatures("Access").is_empty(), "C minds the case");
        assert!(c.names.iter().any(|n| n.name == "while" && !n.function));
        // overloads, and a language that ignores case
        assert!(list("perl").signatures("substr").len() >= 3);
        assert_eq!(list("sql").signatures("count").len(), 2);
        assert!(list("lua").qualified());
    }

    #[test]
    fn parameters_in_the_description() {
        let py = list("python");
        let open = &py.signatures("open")[0];
        assert!(open.text.starts_with("open(name[, mode[, buffering]])"));
        assert_eq!(param(open, 0), "name[");
        assert!(open.text.contains("\nOpen a file using"));
    }

    #[test]
    fn splits_parameters() {
        let text = "f(a: Map<K, V>, g: (x, y) => z, c)";
        let s = Signature {
            text: text.into(),
            params: parameters(text, '(', ')', ','),
        };
        assert_eq!(s.params.len(), 3);
        assert_eq!(param(&s, 0), "a: Map<K, V>");
        assert_eq!(param(&s, 1), "g: (x, y) => z");
        assert!(parameters("f()", '(', ')', ',').is_empty());
    }

    #[test]
    fn own_list() {
        let xml = r#"<NotepadPlus><AutoComplete><Environment ignoreCase="no" startFunc="[" stopFunc="]" paramSeparator=";" terminal="."/>
            <KeyWord name="go" func="yes"><Overload retVal="" descr="Goes."><Param name="x"/><Param name="y"/></Overload></KeyWord>
            </AutoComplete></NotepadPlus>"#;
        let api = ApiList::parse(xml).unwrap();
        assert_eq!(api.signatures("go")[0].text, "go[x; y]\nGoes.");
        assert_eq!(api.terminal, '.');
    }
}
