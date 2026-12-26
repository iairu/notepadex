//! Finer contexts for shortcuts: a condition as in the `"context"` of Zed's
//! keymap.json, `Editor && language == Python`, that says when a key works.
//!
//! What a condition can ask is what [`Facts`] finds: where the keyboard is,
//! and while it is in the text also the document's language and extension,
//! its selection, the mode of Vim or Helix... The names are Zed's where Zed
//! has them. Zed nests its contexts and `a > b` asks for `b` inside `a`;
//! here they are all on one level, and `>` is read as `&&`.

use super::places::Place;
use crate::app::App;
use std::fmt;

/// What can be asked by its name alone.
const FLAGS: [&str; 15] = [
    "Workspace",
    "Editor",
    "Terminal",
    "Explorer",
    "ProjectPanel",
    "SearchResults",
    "AgentPanel",
    "selection",
    "multiple_selections",
    "read_only",
    "showing_completions",
    "in_snippet",
    "debugger_running",
    "VimControl",
    "helix_mode",
];
const VIM_MODES: [&str; 8] = [
    "normal",
    "insert",
    "replace",
    "visual",
    "waiting",
    "command",
    "helix_normal",
    "helix_select",
];
const SYSTEMS: [&str; 4] = ["windows", "macos", "linux", "web"];
/// What has a value, asked with `==` or `!=`.
const VALUES: [&str; 4] = ["language", "extension", "vim_mode", "os"];

/// The longest condition read, and how deep its parentheses go: a file
/// cannot make the program run out of stack.
const LONGEST: usize = 1000;
const DEEPEST: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Test {
    Is(String),
    Equal(String, String),
    NotEqual(String, String),
    Not(Box<Test>),
    And(Box<Test>, Box<Test>),
    Or(Box<Test>, Box<Test>),
}

/// A condition.
#[derive(Debug, Clone, PartialEq)]
pub struct When(Test);

/// Where a key applies: in a place, or when a condition holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Scope {
    Place(Place),
    When(When),
}

impl From<Place> for Scope {
    fn from(p: Place) -> Scope {
        Scope::Place(p)
    }
}

impl Scope {
    /// A condition as typed. One that only names a place is that place.
    pub fn parse(text: &str) -> Result<Scope, String> {
        let when = When::parse(text)?;
        let place = match &when.0 {
            Test::Is(name) => Place::ALL.into_iter().find(|p| {
                context_names(*p)
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(name))
            }),
            _ => None,
        };
        Ok(place.map_or(Scope::When(when), Scope::Place))
    }

    /// As the Shortcut Mapper shows it.
    pub fn title(&self) -> String {
        match self {
            Scope::Place(p) => crate::native_lang::ui(p.title()).to_string(),
            Scope::When(w) => w.to_string(),
        }
    }

    /// Which goes first when both have the key: a condition before a place,
    /// and the one that asks more before the one that asks less.
    pub fn weight(&self) -> usize {
        match self {
            Scope::Place(_) => 0,
            Scope::When(w) => w.0.weight(),
        }
    }
}

/// A place's names in a condition: its own and Zed's.
fn context_names(p: Place) -> &'static [&'static str] {
    match p {
        Place::Editor => &["Editor"],
        Place::Terminal => &["Terminal"],
        Place::Explorer => &["Explorer", "ProjectPanel"],
        Place::SearchResults => &["SearchResults"],
        Place::Agent => &["AgentPanel"],
    }
}

impl Test {
    fn weight(&self) -> usize {
        match self {
            Test::And(a, b) => a.weight() + b.weight(),
            Test::Or(a, b) => a.weight().min(b.weight()),
            _ => 1,
        }
    }

    fn holds(&self, f: &Facts) -> bool {
        match self {
            Test::Is(n) => f.is(n),
            Test::Equal(n, v) => f.equal(n, v),
            Test::NotEqual(n, v) => !f.equal(n, v),
            Test::Not(t) => !t.holds(f),
            Test::And(a, b) => a.holds(f) && b.holds(f),
            Test::Or(a, b) => a.holds(f) || b.holds(f),
        }
    }

    /// The first thing asked that there is no answer to.
    fn unknown(&self) -> Option<String> {
        let known = |list: &[&str], n: &str| list.iter().any(|k| k.eq_ignore_ascii_case(n));
        match self {
            Test::Is(n) if known(&FLAGS, n) => None,
            Test::Is(n) if known(&VALUES, n) => Some(format!("{n} needs a value: {n} == ...")),
            Test::Is(n) => Some(format!("{n} is not known.")),
            Test::Equal(n, v) | Test::NotEqual(n, v) => {
                if !known(&VALUES, n) {
                    return Some(format!("{n} is not known."));
                }
                let of: &[&str] = match n.to_ascii_lowercase().as_str() {
                    "vim_mode" => &VIM_MODES,
                    "os" => &SYSTEMS,
                    _ => return None,
                };
                (!known(of, v)).then(|| format!("{n} is one of {}.", of.join(", ")))
            }
            Test::Not(t) => t.unknown(),
            Test::And(a, b) | Test::Or(a, b) => a.unknown().or_else(|| b.unknown()),
        }
    }

    /// Takes over a `when` of VS Code; None when it asks something that is
    /// not known here.
    fn from_vscode(self) -> Option<Test> {
        let is = |n: &str| Some(Test::Is(n.into()));
        let both =
            |a: Test, b: Test| Some((Box::new(a.from_vscode()?), Box::new(b.from_vscode()?)));
        match self {
            Test::Is(n) => match n.as_str() {
                "editorTextFocus" | "editorFocus" | "textInputFocus" => is("Editor"),
                "terminalFocus" => is("Terminal"),
                "filesExplorerFocus" | "explorerViewletFocus" => is("Explorer"),
                "searchViewletFocus" => is("SearchResults"),
                "editorReadonly" => is("read_only"),
                "editorHasSelection" => is("selection"),
                "editorHasMultipleSelections" => is("multiple_selections"),
                "suggestWidgetVisible" => is("showing_completions"),
                "inSnippetMode" => is("in_snippet"),
                "inDebugMode" => is("debugger_running"),
                "isWindows" => Some(Test::Equal("os".into(), "windows".into())),
                "isLinux" => Some(Test::Equal("os".into(), "linux".into())),
                "isMac" => Some(Test::Equal("os".into(), "macos".into())),
                _ => None,
            },
            Test::Equal(n, v) => {
                let (n, v) = vscode_value(&n, v)?;
                Some(Test::Equal(n, v))
            }
            Test::NotEqual(n, v) => {
                let (n, v) = vscode_value(&n, v)?;
                Some(Test::NotEqual(n, v))
            }
            Test::Not(t) => Some(Test::Not(Box::new(t.from_vscode()?))),
            Test::And(a, b) => both(*a, *b).map(|(a, b)| Test::And(a, b)),
            Test::Or(a, b) => both(*a, *b).map(|(a, b)| Test::Or(a, b)),
        }
    }

    /// Asks more than where the keyboard is and whether the text can be
    /// changed.
    fn finer(&self) -> bool {
        match self {
            Test::Is(n) => {
                n != "read_only"
                    && !Place::ALL
                        .iter()
                        .any(|p| context_names(*p).contains(&n.as_str()))
            }
            Test::Equal(..) | Test::NotEqual(..) => true,
            Test::Not(t) => t.finer(),
            Test::And(a, b) | Test::Or(a, b) => a.finer() || b.finer(),
        }
    }
}

fn vscode_value(name: &str, value: String) -> Option<(String, String)> {
    let (name, value) = match name {
        "editorLangId" | "resourceLangId" => {
            let zed = crate::profiles::vscode::language_name(&value);
            ("language", zed.map_or(value, str::to_string))
        }
        "resourceExtname" => ("extension", value.trim_start_matches('.').to_string()),
        "vim.mode" => {
            let mode = match value.as_str() {
                "VisualLine" | "VisualBlock" => "visual".into(),
                v => v.to_ascii_lowercase(),
            };
            if !VIM_MODES.contains(&mode.as_str()) {
                return None;
            }
            ("vim_mode", mode)
        }
        _ => return None,
    };
    Some((name.to_string(), value))
}

/// A name or value, in quotes when it could not be read back without.
fn word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(is_word) {
        s.to_string()
    } else {
        format!("\"{s}\"")
    }
}

impl fmt::Display for Test {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = |t: &Test| match t {
            Test::Or(..) => format!("({t})"),
            _ => t.to_string(),
        };
        match self {
            Test::Is(n) => f.write_str(&word(n)),
            Test::Equal(n, v) => write!(f, "{} == {}", word(n), word(v)),
            Test::NotEqual(n, v) => write!(f, "{} != {}", word(n), word(v)),
            Test::Not(t) => match t.as_ref() {
                Test::Is(_) => write!(f, "!{t}"),
                _ => write!(f, "!({t})"),
            },
            Test::And(a, b) => write!(f, "{} && {}", inner(a), inner(b)),
            Test::Or(a, b) => write!(f, "{a} || {b}"),
        }
    }
}

impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl When {
    pub fn parse(text: &str) -> Result<When, String> {
        if text.len() > LONGEST {
            return Err("The condition is too long.".into());
        }
        let mut p = Parser {
            rest: text,
            depth: 0,
        };
        p.skip();
        if p.rest.is_empty() {
            return Err("There is no condition.".into());
        }
        let test = p.or()?;
        match p.rest.chars().next() {
            Some(c) => Err(format!("{c} is not expected there.")),
            None => Ok(When(test)),
        }
    }

    /// A VS Code `when` that asks more than one place does, all of it
    /// known here.
    pub fn from_vscode(when: &str) -> Option<When> {
        let test = When::parse(when).ok()?.0.from_vscode()?;
        test.finer().then_some(When(test))
    }

    pub fn unknown(&self) -> Option<String> {
        self.0.unknown()
    }

    pub fn holds(&self, f: &Facts) -> bool {
        self.0.holds(f)
    }

    pub fn and(self, other: When) -> When {
        When(Test::And(Box::new(self.0), Box::new(other.0)))
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '#')
}

struct Parser<'a> {
    rest: &'a str,
    depth: usize,
}

impl Parser<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn take(&mut self, sign: &str) -> bool {
        match self.rest.strip_prefix(sign) {
            Some(r) => {
                self.rest = r;
                self.skip();
                true
            }
            None => false,
        }
    }

    fn or(&mut self) -> Result<Test, String> {
        let mut t = self.and()?;
        while self.take("||") {
            t = Test::Or(Box::new(t), Box::new(self.and()?));
        }
        Ok(t)
    }

    fn and(&mut self) -> Result<Test, String> {
        let mut t = self.one()?;
        while self.take("&&") || self.take(">") {
            t = Test::And(Box::new(t), Box::new(self.one()?));
        }
        Ok(t)
    }

    fn one(&mut self) -> Result<Test, String> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err("The condition has too many parentheses.".into());
        }
        let t = if self.take("!") {
            Test::Not(Box::new(self.one()?))
        } else if self.take("(") {
            let t = self.or()?;
            if !self.take(")") {
                return Err("A ) is missing.".into());
            }
            t
        } else {
            let name = self.word()?;
            if self.take("==") {
                Test::Equal(name, self.word()?)
            } else if self.take("!=") {
                Test::NotEqual(name, self.word()?)
            } else {
                Test::Is(name)
            }
        };
        self.depth -= 1;
        Ok(t)
    }

    fn word(&mut self) -> Result<String, String> {
        let Some(first) = self.rest.chars().next() else {
            return Err("The condition is not finished.".into());
        };
        let (word, rest) = if matches!(first, '"' | '\'') {
            let inside = &self.rest[1..];
            let end = inside
                .find(first)
                .ok_or_else(|| format!("A {first} is missing."))?;
            (&inside[..end], &inside[end + 1..])
        } else {
            let end = self.rest.find(|c| !is_word(c)).unwrap_or(self.rest.len());
            self.rest.split_at(end)
        };
        // a " could not be written back
        if word.is_empty() || word.contains('"') {
            return Err(format!("{first} is not expected there."));
        }
        let word = word.to_string();
        self.rest = rest;
        self.skip();
        Ok(word)
    }
}

/// What is so now, for the conditions.
#[derive(Default)]
pub struct Facts {
    names: Vec<&'static str>,
    values: Vec<(&'static str, String)>,
}

impl Facts {
    fn is(&self, name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(name))
    }

    fn equal(&self, name: &str, value: &str) -> bool {
        self.values
            .iter()
            .any(|(n, v)| n.eq_ignore_ascii_case(name) && v.eq_ignore_ascii_case(value))
    }

    /// `place` is where the keyboard is.
    pub fn now(app: &App, place: Option<Place>) -> Facts {
        let mut f = Facts::default();
        f.names.push("Workspace");
        f.values.push(("os", system().into()));
        if crate::debugger::is_live(app) {
            f.names.push("debugger_running");
        }
        if let Some(p) = place {
            f.names.extend(context_names(p));
        }
        if place == Some(Place::Editor) && !app.tabs.is_empty() {
            f.text(app);
        }
        f
    }

    /// About the document being edited.
    fn text(&mut self, app: &App) {
        let index = app.active.min(app.tabs.len() - 1);
        let doc_index = crate::views::document_index(app, index);
        let view = &app.tabs[index].view;
        let doc = &app.tabs[doc_index].doc;
        for name in language_names(app, doc_index) {
            self.values.push(("language", name.to_string()));
        }
        if let Some(e) = extension(app, doc_index) {
            self.values.push(("extension", e));
        }
        let flags = [
            (
                "selection",
                !doc.sel.is_empty() || doc.extra.iter().any(|s| !s.is_empty()),
            ),
            ("multiple_selections", doc.has_multiple()),
            ("read_only", app.tabs[doc_index].view.read_only),
            ("showing_completions", view.lsp.completion.is_some()),
            ("in_snippet", view.snippets.session.is_some()),
        ];
        let on = flags.into_iter().filter(|(_, on)| *on);
        self.names.extend(on.map(|(n, _)| n));
        let mode = if crate::vim::enabled(app) {
            app.vim.context()
        } else if crate::helix::enabled(app) {
            self.names.push("helix_mode");
            app.helix.context()
        } else {
            return;
        };
        if matches!(mode, "normal" | "visual" | "helix_normal" | "helix_select") {
            self.names.push("VimControl");
        }
        self.values.push(("vim_mode", mode.into()));
    }
}

fn system() -> &'static str {
    if crate::platform::IS_WEB {
        "web"
    } else {
        std::env::consts::OS
    }
}

/// The names the language of a document goes by: Zed's, the Language
/// menu's and `langs.xml`'s.
fn language_names(app: &App, doc_index: usize) -> impl Iterator<Item = &'static str> {
    let language = crate::lsp::language_of(app, doc_index);
    let path = app.tabs[doc_index].doc.path.as_deref();
    let file = path.and_then(|p| p.file_name()).and_then(|n| n.to_str());
    let names = crate::settings_json::names_of(language, file);
    names.into_iter().filter(|n| !n.is_empty())
}

fn extension(app: &App, doc_index: usize) -> Option<String> {
    let path = app.tabs[doc_index].doc.path.as_deref()?;
    Some(path.extension()?.to_string_lossy().to_lowercase())
}

/// Conditions to pick from, those of the document in front first.
pub fn examples(app: &App) -> Vec<String> {
    let equal = |n: &str, v: &str| Test::Equal(n.into(), v.into()).to_string();
    let mut out = Vec::new();
    if !app.tabs.is_empty() {
        let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
        out.extend(
            language_names(app, index)
                .next()
                .map(|n| equal("language", n)),
        );
        out.extend(extension(app, index).map(|e| equal("extension", &e)));
    }
    let shown = |n: &&&str| !matches!(**n, "Workspace" | "ProjectPanel" | "helix_mode");
    out.extend(FLAGS.iter().filter(shown).map(|n| n.to_string()));
    out.extend(VIM_MODES.iter().map(|m| equal("vim_mode", m)));
    out.extend(SYSTEMS.iter().map(|s| equal("os", s)));
    let user: Vec<String> = app.udl.langs.iter().map(|l| l.name.clone()).collect();
    let languages = crate::file_prefs::language_names(&user);
    out.extend(languages.iter().map(|l| equal("language", l)));
    let mut seen = std::collections::HashSet::new();
    out.retain(|e| !e.contains("\"\"") && seen.insert(e.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            names: vec!["Workspace", "Editor", "selection"],
            values: vec![
                ("language", "Shell Script".into()),
                ("language", "bash".into()),
                ("extension", "sh".into()),
            ],
        }
    }

    #[test]
    fn conditions_hold_or_not() {
        let holds = |s: &str| When::parse(s).unwrap().holds(&facts());
        for yes in [
            "Editor",
            "Editor && language == bash",
            "Editor&&language==Bash",
            "language == \"shell script\"",
            "language != python",
            "!Terminal",
            "Terminal || extension == 'sh'",
            "Workspace > Editor && selection",
            "Terminal && read_only || Editor",
            "!(Terminal || read_only)",
            "!!Editor",
        ] {
            assert!(holds(yes), "{yes}");
        }
        for no in [
            "Terminal",
            "language == python",
            "language != bash",
            "!Editor",
            "Terminal && (read_only || Editor)",
            "vim_mode == normal",
        ] {
            assert!(!holds(no), "{no}");
        }
    }

    #[test]
    fn written_as_it_is_read() {
        for (typed, written) in [
            ("Editor&&language==C++", "Editor && language == C++"),
            ("language=='Vue.js'", "language == Vue.js"),
            ("(a||b)&&c", "(a || b) && c"),
            ("a||b&&c", "a || b && c"),
            ("!(a&&b)", "!(a && b)"),
            ("!!a", "!(!a)"),
            (
                "language == \"Shell Script\"",
                "language == \"Shell Script\"",
            ),
        ] {
            let w = When::parse(typed).unwrap();
            assert_eq!(w.to_string(), written);
            assert_eq!(When::parse(written).unwrap().to_string(), written);
        }
    }

    #[test]
    fn mistakes_are_told() {
        let deep = format!("{}a{}", "(".repeat(200), ")".repeat(200));
        let long = "a && ".repeat(1000) + "a";
        for bad in [
            "",
            "  ",
            "Editor &&",
            "&& Editor",
            "a b",
            "(a",
            "a)",
            "a ==",
            "a = b",
            "a & b",
            "\"a",
            "\"\"",
            "'a\"b'",
            "é ==€",
            &deep,
            &long,
            &"!".repeat(900),
        ] {
            assert!(When::parse(bad).is_err(), "{bad}");
        }
        let unknown = |s: &str| When::parse(s).unwrap().unknown().is_some();
        assert!(unknown("Editor && langauge == python"));
        assert!(unknown("language"));
        assert!(unknown("vim_mode == nromal"));
        assert!(!unknown("Editor && (language == Zeta || !read_only)"));
    }

    #[test]
    fn a_place_alone_is_that_place() {
        let of = |s: &str| Scope::parse(s).unwrap();
        assert_eq!(of("Terminal"), Scope::Place(Place::Terminal));
        assert_eq!(of("ProjectPanel"), Scope::Place(Place::Explorer));
        let editor = Scope::Place(Place::Editor);
        assert!(of("language == c").weight() > editor.weight());
        assert!(of("Editor && language == c").weight() > of("language == c").weight());
    }

    #[test]
    fn whens_of_vs_code() {
        let of = |s: &str| When::from_vscode(s).map(|w| w.to_string());
        assert_eq!(
            of("editorTextFocus && !editorReadonly && editorLangId == 'cpp'").as_deref(),
            Some("Editor && !read_only && language == C++")
        );
        assert_eq!(
            of("vim.mode == 'VisualLine' && resourceExtname == .md").as_deref(),
            Some("vim_mode == visual && extension == md")
        );
        // one place and no more, and what is not known
        assert_eq!(of("editorTextFocus && !editorReadonly"), None);
        assert_eq!(of("terminalFocus"), None);
        assert_eq!(of("editorLangId == 'c' && config.x.y"), None);
        assert_eq!(of("resourceFilename =~ /a/"), None);
    }
}
