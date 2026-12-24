//! EditorConfig (<https://editorconfig.org>): the `.editorconfig` files of
//! a file's folder and the folders above it, read into the settings that
//! apply to that file.
//!
//! Supported properties: `indent_style`, `indent_size`, `tab_width`,
//! `end_of_line`, `charset`, `trim_trailing_whitespace`,
//! `insert_final_newline` and `max_line_length`, with the glob syntax of the EditorConfig
//! specification (`*`, `**`, `?`, `[seq]`, `[!seq]`, `{a,b}`, `{1..9}`).

use std::path::{Path, PathBuf};

use crate::{Encoding, Eol};

/// The name of an EditorConfig file.
pub const FILE_NAME: &str = ".editorconfig";

/// `indent_size`: a number of columns, or `tab` (the tab width).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentSize {
    Columns(usize),
    Tab,
}

/// The EditorConfig properties that apply to one file. `None` is a
/// property no section sets (or one set to `unset`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorConfig {
    /// `indent_style`: `Some(true)` for `space`, `Some(false)` for `tab`.
    pub indent_spaces: Option<bool>,
    pub indent_size: Option<IndentSize>,
    pub tab_width: Option<usize>,
    pub end_of_line: Option<Eol>,
    pub charset: Option<Encoding>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    /// `max_line_length`: the column to wrap at and draw a ruler at
    /// (`off` leaves it unset).
    pub max_line_length: Option<usize>,
    /// The `.editorconfig` files that were read, the closest first.
    pub sources: Vec<PathBuf>,
}

impl EditorConfig {
    /// Settings for `path`, read from the `.editorconfig` files on disk.
    pub fn for_path(path: &Path) -> EditorConfig {
        resolve(path, |p| crate::fs::read_to_string(p).ok())
    }

    /// No property is set.
    pub fn is_empty(&self) -> bool {
        self.indent_spaces.is_none()
            && self.indent_size.is_none()
            && self.tab_width.is_none()
            && self.end_of_line.is_none()
            && self.charset.is_none()
            && self.trim_trailing_whitespace.is_none()
            && self.insert_final_newline.is_none()
            && self.max_line_length.is_none()
    }

    /// Columns of one level of indentation, when set (`indent_size`, or
    /// the tab width for `indent_size = tab`).
    pub fn indent_columns(&self) -> Option<usize> {
        match self.indent_size {
            Some(IndentSize::Columns(n)) => Some(n),
            Some(IndentSize::Tab) => self.tab_width,
            None => None,
        }
    }

    /// Columns a tab character advances to, when set (`tab_width`, else
    /// a numeric `indent_size`).
    pub fn tab_columns(&self) -> Option<usize> {
        self.tab_width.or(match self.indent_size {
            Some(IndentSize::Columns(n)) => Some(n),
            _ => None,
        })
    }
}

/// Settings for `path`, reading each `.editorconfig` file with `read`
/// (`None` for a file that does not exist).
pub fn resolve(path: &Path, read: impl Fn(&Path) -> Option<String>) -> EditorConfig {
    // the files from the closest folder up to the first `root = true`
    let mut files = Vec::new();
    let mut dir = path.parent();
    while let Some(d) = dir {
        let candidate = d.join(FILE_NAME);
        if let Some(text) = read(&candidate) {
            let parsed = parse(&text);
            let root = parsed.root;
            files.push((d.to_path_buf(), candidate, parsed));
            if root {
                break;
            }
        }
        dir = d.parent();
    }
    let mut props: Vec<(String, String)> = Vec::new();
    for (dir, _, file) in files.iter().rev() {
        let Some(relative) = relative_path(path, dir) else {
            continue;
        };
        for section in &file.sections {
            if glob_matches(&section.glob, &relative) {
                for (k, v) in &section.pairs {
                    match props.iter_mut().find(|(key, _)| key == k) {
                        Some(slot) => slot.1 = v.clone(),
                        None => props.push((k.clone(), v.clone())),
                    }
                }
            }
        }
    }
    let mut config = EditorConfig {
        sources: files.into_iter().map(|(_, p, _)| p).collect(),
        ..Default::default()
    };
    for (key, value) in &props {
        let value = value.as_str();
        match key.as_str() {
            "indent_style" => {
                config.indent_spaces = match value {
                    "space" => Some(true),
                    "tab" => Some(false),
                    _ => None,
                }
            }
            "indent_size" => {
                config.indent_size = match value {
                    "tab" => Some(IndentSize::Tab),
                    n => positive(n).map(IndentSize::Columns),
                }
            }
            "tab_width" => config.tab_width = positive(value),
            "end_of_line" => {
                config.end_of_line = match value {
                    "lf" => Some(Eol::Unix),
                    "crlf" => Some(Eol::Windows),
                    "cr" => Some(Eol::Mac),
                    _ => None,
                }
            }
            "charset" => {
                config.charset = match value {
                    // Latin-1 whatever the system's ANSI code page is
                    "latin1" => Some(Encoding::CodePage(28591)),
                    "utf-8" => Some(Encoding::Utf8),
                    "utf-8-bom" => Some(Encoding::Utf8Bom),
                    "utf-16be" => Some(Encoding::Utf16BeBom),
                    "utf-16le" => Some(Encoding::Utf16LeBom),
                    _ => None,
                }
            }
            "trim_trailing_whitespace" => config.trim_trailing_whitespace = boolean(value),
            "insert_final_newline" => config.insert_final_newline = boolean(value),
            "max_line_length" => {
                config.max_line_length = value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=10_000).contains(n))
            }
            _ => {}
        }
    }
    // `indent_style = tab` alone indents by one tab
    if config.indent_spaces == Some(false) && config.indent_size.is_none() {
        config.indent_size = Some(IndentSize::Tab);
    }
    config
}

fn positive(value: &str) -> Option<usize> {
    value
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=256).contains(n))
}

fn boolean(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `path` relative to `dir`, with `/` between its parts.
fn relative_path(path: &Path, dir: &Path) -> Option<String> {
    let rest = path.strip_prefix(dir).ok()?;
    let parts: Vec<String> = rest
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// One parsed `.editorconfig` file.
#[derive(Debug, Default)]
pub struct File {
    /// `root = true` in the preamble: the search stops here.
    pub root: bool,
    pub sections: Vec<Section>,
}

#[derive(Debug)]
pub struct Section {
    pub glob: String,
    /// Keys in lower case; the values of known keys in lower case.
    pub pairs: Vec<(String, String)>,
}

/// Reads the text of an `.editorconfig` file.
pub fn parse(text: &str) -> File {
    let mut file = File::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            if let Some(end) = line.rfind(']') {
                file.sections.push(Section {
                    glob: line[1..end].to_string(),
                    pairs: Vec::new(),
                });
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let mut value = value.trim().to_string();
        if key.is_empty() {
            continue;
        }
        let known = [
            "indent_style",
            "indent_size",
            "tab_width",
            "end_of_line",
            "charset",
            "trim_trailing_whitespace",
            "insert_final_newline",
            "max_line_length",
            "root",
        ];
        if known.contains(&key.as_str()) {
            value = value.to_ascii_lowercase();
        }
        match file.sections.last_mut() {
            Some(section) => section.pairs.push((key, value)),
            None if key == "root" => file.root = value == "true",
            None => {}
        }
    }
    file
}

// ----- globs -----------------------------------------------------------------

#[derive(Debug, Clone)]
enum Tok {
    Lit(char),
    /// `?`
    One,
    /// `*`
    Star,
    /// `**`
    Stars,
    /// `[...]`, `[!...]`
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    /// `{a,b,c}`
    Alt(Vec<Vec<Tok>>),
    /// `{n1..n2}`
    Num(i64, i64),
}

/// Longer globs match nothing.
const LONGEST: usize = 4096;
/// A glob like `*a*a*a*a*` has more ways to match than can be tried. It
/// comes with a project, so it must not be able to stop NotepadEX.
const STEPS: usize = 200_000;

/// Whether section glob `glob` matches `relative`, the path of a file
/// from the folder of the `.editorconfig` file, `/` between its parts.
pub fn glob_matches(glob: &str, relative: &str) -> bool {
    let chars: Vec<char> = glob.chars().take(LONGEST + 1).collect();
    if chars.len() > LONGEST {
        return false;
    }
    let path: Vec<char> = relative.chars().collect();
    if chars.contains(&'/') {
        let toks = compile(chars.strip_prefix(&['/']).unwrap_or(&chars));
        return matches(&toks, &path, &mut { STEPS });
    }
    // a glob without `/` matches the file name in any folder
    let toks = compile(&chars);
    let mut steps = STEPS;
    matches(&toks, &path, &mut steps)
        || path
            .iter()
            .enumerate()
            .any(|(i, &c)| c == '/' && matches(&toks, &path[i + 1..], &mut steps))
}

fn compile(p: &[char]) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '\\' if i + 1 < p.len() => {
                out.push(Tok::Lit(p[i + 1]));
                i += 2;
            }
            '*' if p.get(i + 1) == Some(&'*') => {
                out.push(Tok::Stars);
                i += 2;
            }
            '*' => {
                out.push(Tok::Star);
                i += 1;
            }
            '?' => {
                out.push(Tok::One);
                i += 1;
            }
            '[' => match class(p, i) {
                Some((tok, next)) => {
                    out.push(tok);
                    i = next;
                }
                None => {
                    out.push(Tok::Lit('['));
                    i += 1;
                }
            },
            '{' => match braces(p, i) {
                Some((tok, next)) => {
                    out.push(tok);
                    i = next;
                }
                None => {
                    out.push(Tok::Lit('{'));
                    i += 1;
                }
            },
            c => {
                out.push(Tok::Lit(c));
                i += 1;
            }
        }
    }
    out
}

/// `[...]` starting at `p[start]`: the token and the index after `]`.
fn class(p: &[char], start: usize) -> Option<(Tok, usize)> {
    let mut i = start + 1;
    let negated = matches!(p.get(i), Some('!') | Some('^'));
    if negated {
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    while i < p.len() {
        let mut c = p[i];
        if c == ']' && !first {
            return Some((Tok::Class { negated, ranges }, i + 1));
        }
        if c == '/' {
            return None;
        }
        if c == '\\' && i + 1 < p.len() {
            i += 1;
            c = p[i];
        }
        first = false;
        if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|&e| e != ']') {
            ranges.push((c, p[i + 2]));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

/// `{...}` starting at `p[start]`: the token and the index after `}`.
fn braces(p: &[char], start: usize) -> Option<(Tok, usize)> {
    // the matching `}`, and the top-level commas
    let mut depth = 0;
    let mut commas = Vec::new();
    let mut end = None;
    let mut i = start;
    while i < p.len() {
        match p[i] {
            '\\' => i += 1,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(i),
            _ => {}
        }
        i += 1;
    }
    let end = end?;
    let inner: String = p[start + 1..end].iter().collect();
    if commas.is_empty() {
        let (a, b) = inner.split_once("..")?;
        let (a, b) = (a.parse::<i64>().ok()?, b.parse::<i64>().ok()?);
        return Some((Tok::Num(a.min(b), a.max(b)), end + 1));
    }
    let mut alts = Vec::new();
    let mut from = start + 1;
    for &c in commas.iter().chain(std::iter::once(&end)) {
        alts.push(compile(&p[from..c]));
        from = c + 1;
    }
    Some((Tok::Alt(alts), end + 1))
}

fn matches(toks: &[Tok], s: &[char], steps: &mut usize) -> bool {
    if *steps == 0 {
        return false;
    }
    *steps -= 1;
    let Some((tok, rest)) = toks.split_first() else {
        return s.is_empty();
    };
    match tok {
        Tok::Lit(c) => s.first() == Some(c) && matches(rest, &s[1..], steps),
        Tok::One => s.first().is_some_and(|&c| c != '/') && matches(rest, &s[1..], steps),
        Tok::Star => {
            for n in 0..=s.len() {
                if matches(rest, &s[n..], steps) {
                    return true;
                }
                if s.get(n) == Some(&'/') {
                    break;
                }
            }
            false
        }
        Tok::Stars => (0..=s.len()).any(|n| matches(rest, &s[n..], steps)),
        Tok::Class { negated, ranges } => match s.first() {
            Some(&c) if c != '/' => {
                let hit = ranges.iter().any(|&(a, b)| a <= c && c <= b);
                hit != *negated && matches(rest, &s[1..], steps)
            }
            _ => false,
        },
        Tok::Alt(alts) => alts.iter().any(|alt| {
            let mut joined = alt.clone();
            joined.extend_from_slice(rest);
            matches(&joined, s, steps)
        }),
        Tok::Num(lo, hi) => {
            let sign = usize::from(s.first() == Some(&'-'));
            let digits = s[sign..].iter().take_while(|c| c.is_ascii_digit()).count();
            (1..=digits).rev().any(|n| {
                let text: String = s[..sign + n].iter().collect();
                text.parse::<i64>().is_ok_and(|v| *lo <= v && v <= *hi)
                    && matches(rest, &s[sign + n..], steps)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn m(glob: &str, path: &str) -> bool {
        glob_matches(glob, path)
    }

    /// Found by the damaged files (crates/nex-damaged): it took for ever.
    #[test]
    fn globs_that_never_end() {
        let start = std::time::Instant::now();
        assert!(!m(
            &"*a".repeat(40),
            &"a".repeat(80).replace("aaaa", "aaab")
        ));
        assert!(!m(&"{".repeat(100_000), "a.txt"));
        assert!(start.elapsed().as_secs() < 5);
    }

    #[test]
    fn globs() {
        assert!(m("*", "a.txt"));
        assert!(m("*", "src/a.txt"));
        assert!(m("*.py", "x/y/z.py"));
        assert!(!m("*.py", "z.pyc"));
        assert!(m("Makefile", "sub/Makefile"));
        assert!(m("lib/**.js", "lib/a/b/c.js"));
        assert!(!m("lib/**.js", "x/lib/c.js"));
        assert!(m("/lib/*.js", "lib/c.js"));
        assert!(!m("lib/*.js", "lib/a/c.js"));
        assert!(m("*.{js,py}", "a.py"));
        assert!(m("*.{js,py}", "a.js"));
        assert!(!m("*.{js,py}", "a.rs"));
        assert!(m("{package.json,.travis.yml}", "package.json"));
        assert!(m("file{1..3}.txt", "file2.txt"));
        assert!(!m("file{1..3}.txt", "file4.txt"));
        assert!(m("file{-3..3}.txt", "file-2.txt"));
        assert!(m("[abc].txt", "b.txt"));
        assert!(!m("[!abc].txt", "b.txt"));
        assert!(m("[a-c].txt", "c.txt"));
        assert!(m("?.txt", "a.txt"));
        assert!(!m("?.txt", "ab.txt"));
        assert!(m("{single}.txt", "{single}.txt"));
        assert!(m("*.{md,{c,h}pp}", "x.hpp"));
        assert!(m("a\\*b", "a*b"));
        assert!(!m("a\\*b", "axb"));
    }

    fn fs(files: &[(&str, &str)]) -> impl Fn(&Path) -> Option<String> {
        let map: HashMap<PathBuf, String> = files
            .iter()
            .map(|(p, t)| (PathBuf::from(p), t.to_string()))
            .collect();
        move |p: &Path| map.get(p).cloned()
    }

    #[test]
    fn max_line_length_is_a_column_or_off() {
        let read = fs(&[(
            "/r/.editorconfig",
            "root = true\n[*]\nmax_line_length = 100\n[*.md]\nmax_line_length = OFF\n[*.txt]\nmax_line_length = x\n",
        )]);
        assert_eq!(
            resolve(Path::new("/r/a.rs"), &read).max_line_length,
            Some(100)
        );
        assert_eq!(resolve(Path::new("/r/a.md"), &read).max_line_length, None);
        assert_eq!(resolve(Path::new("/r/a.txt"), &read).max_line_length, None);
        assert!(!resolve(Path::new("/r/a.rs"), &read).is_empty());
    }

    #[test]
    fn resolves_nested_files() {
        let read = fs(&[
            (
                "/r/.editorconfig",
                "root = true\n\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = lf\ncharset = utf-8\ntrim_trailing_whitespace = true\ninsert_final_newline = true\n\n[Makefile]\nindent_style = tab\n\n[*.md]\ntrim_trailing_whitespace = false\n",
            ),
            ("/r/sub/.editorconfig", "[*.js]\nindent_size = 2\nend_of_line = CRLF\n"),
            ("/.editorconfig", "[*]\ncharset = latin1\n"),
        ]);
        let c = resolve(Path::new("/r/sub/a.js"), &read);
        assert_eq!(c.indent_spaces, Some(true));
        assert_eq!(c.indent_size, Some(IndentSize::Columns(2)));
        assert_eq!(c.tab_columns(), Some(2));
        assert_eq!(c.end_of_line, Some(Eol::Windows));
        // the file above the root is not read
        assert_eq!(c.charset, Some(Encoding::Utf8));
        assert_eq!(c.sources.len(), 2);

        let c = resolve(Path::new("/r/Makefile"), &read);
        assert_eq!(c.indent_spaces, Some(false));
        assert_eq!(c.indent_columns(), Some(4));

        let c = resolve(Path::new("/r/README.md"), &read);
        assert_eq!(c.trim_trailing_whitespace, Some(false));

        let c = resolve(Path::new("/elsewhere/x.txt"), &read);
        assert_eq!(c.charset, Some(Encoding::CodePage(28591)));
        assert!(resolve(Path::new("/nowhere/x"), fs(&[])).is_empty());
    }

    #[test]
    fn tab_style_and_unset() {
        let read = fs(&[(
            "/p/.editorconfig",
            "root=true\n[*]\nindent_style=tab\ntab_width=8\n[*.txt]\nindent_style=unset\n",
        )]);
        let c = resolve(Path::new("/p/a.c"), &read);
        assert_eq!(c.indent_size, Some(IndentSize::Tab));
        assert_eq!(c.indent_columns(), Some(8));
        assert_eq!(c.tab_columns(), Some(8));
        let c = resolve(Path::new("/p/a.txt"), &read);
        assert_eq!(c.indent_spaces, None);
    }

    #[test]
    fn reads_files_on_disk() {
        let root = std::env::temp_dir().join(format!("nex-editorconfig-{}", std::process::id()));
        let sub = root.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            root.join(FILE_NAME),
            "root = true\n[*.txt]\ncharset = latin1\nend_of_line = crlf\n",
        )
        .unwrap();
        let file = sub.join("a.txt");
        std::fs::write(&file, [b'c', b'a', b'f', 0xE9]).unwrap();
        let c = EditorConfig::for_path(&file);
        assert_eq!(c.charset, Some(Encoding::CodePage(28591)));
        assert_eq!(c.end_of_line, Some(Eol::Windows));
        let doc = crate::Document::from_bytes_as(&std::fs::read(&file).unwrap(), c.charset);
        assert_eq!(doc.text(), "caf\u{e9}");
        assert_eq!(doc.encoding, Encoding::CodePage(28591));
        assert!(EditorConfig::for_path(&sub.join("b.rs")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
