//! The TODO, FIXME and other marked comments of source files.
//!
//! Only comments are read, by a small table of each language's comment and
//! string marks, so `"TODO"` in a string or `Todo` in a name is left out. A
//! mark counts at the start of a comment, or anywhere in one when `:` or
//! `(` follows it.

/// A marked comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub line: usize,
    /// The char column of the mark.
    pub col: usize,
    /// `TODO`, `FIXME`...
    pub mark: String,
    /// `mia` of `TODO(mia): ...`.
    pub who: Option<String>,
    pub text: String,
}

/// The marks looked for unless the settings say otherwise.
pub const DEFAULT_MARKS: &str = "TODO, FIXME, HACK, XXX, BUG";

#[derive(Debug, Clone, Copy)]
pub struct Syntax {
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    quotes: &'static str,
    /// `"""` strings (Python).
    triple: bool,
}

const C: Syntax = Syntax {
    line: &["//"],
    block: &[("/*", "*/")],
    quotes: "\"'`",
    triple: false,
};
const HASH: Syntax = Syntax {
    line: &["#"],
    block: &[],
    quotes: "\"'",
    triple: false,
};

/// The comments of a file by its name; none for a file that has none (or
/// is not known).
pub fn syntax_of(file_name: &str) -> Option<Syntax> {
    let name = file_name.to_ascii_lowercase();
    match name.as_str() {
        "makefile" | "dockerfile" | "cmakelists.txt" | "gemfile" | "rakefile" | "justfile" => {
            return Some(HASH)
        }
        _ => {}
    }
    let ext = name.rsplit_once('.')?.1;
    Some(match ext {
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "ino" | "cs" | "java" | "js"
        | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "go" | "rs" | "swift" | "kt"
        | "kts" | "scala" | "dart" | "groovy" | "gradle" | "proto" | "glsl" | "hlsl" | "wgsl"
        | "frag" | "vert" | "zig" | "sol" | "scss" | "less" | "jsonc" | "json5" | "m" | "mm"
        | "v" | "sv" | "d" | "pas" | "as" => C,
        "css" => Syntax { line: &[], ..C },
        "php" => Syntax {
            line: &["//", "#"],
            ..C
        },
        "vue" | "svelte" | "astro" => Syntax {
            block: &[("/*", "*/"), ("<!--", "-->")],
            ..C
        },
        "py" | "pyw" | "pyi" => Syntax {
            triple: true,
            ..HASH
        },
        "rb" | "sh" | "bash" | "zsh" | "fish" | "pl" | "pm" | "yml" | "yaml" | "toml" | "r"
        | "jl" | "mk" | "cmake" | "nix" | "conf" | "ex" | "exs" | "cr" | "nim" | "tcl" | "awk"
        | "gd" | "graphql" => HASH,
        "tf" | "hcl" => Syntax {
            line: &["#", "//"],
            block: &[("/*", "*/")],
            ..HASH
        },
        "ps1" | "psm1" => Syntax {
            block: &[("<#", "#>")],
            ..HASH
        },
        "ini" | "properties" | "cfg" => Syntax {
            line: &[";", "#"],
            quotes: "",
            ..HASH
        },
        "sql" => Syntax { line: &["--"], ..C },
        "lua" => Syntax {
            line: &["--"],
            block: &[("--[[", "]]")],
            ..HASH
        },
        "hs" | "elm" => Syntax {
            line: &["--"],
            block: &[("{-", "-}")],
            quotes: "\"",
            triple: false,
        },
        "ada" | "adb" | "ads" | "vhd" | "vhdl" => Syntax {
            line: &["--"],
            quotes: "\"",
            ..HASH
        },
        "lisp" | "clj" | "cljs" | "scm" | "el" | "rkt" | "asm" | "ahk" => Syntax {
            line: &[";"],
            quotes: "\"",
            ..HASH
        },
        "tex" | "sty" | "erl" | "hrl" => Syntax {
            line: &["%"],
            quotes: "",
            ..HASH
        },
        "vb" | "vbs" | "bas" => Syntax {
            line: &["'"],
            quotes: "\"",
            ..HASH
        },
        "bat" | "cmd" => Syntax {
            line: &["rem ", "::"],
            quotes: "",
            ..HASH
        },
        "html" | "htm" | "xml" | "xhtml" | "svg" | "xaml" | "md" | "markdown" | "mdx" => Syntax {
            line: &[],
            block: &[("<!--", "-->")],
            quotes: "",
            triple: false,
        },
        _ => return None,
    })
}

/// The marked comments of `text`.
pub fn scan(text: &str, syntax: &Syntax, marks: &[String]) -> Vec<Comment> {
    let mut out = Vec::new();
    // (most files have none)
    if !marks.iter().any(|m| text.contains(m.as_str())) {
        return out;
    }
    // the end of the block comment or `"""` string the line starts in
    let mut inside: Option<(&'static str, bool)> = None;
    for (line, raw) in text.lines().enumerate() {
        let mut i = 0;
        while i < raw.len() {
            let rest = &raw[i..];
            if let Some((end, comment)) = inside {
                let stop = rest.find(end);
                if comment {
                    let part = &rest[..stop.unwrap_or(rest.len())];
                    marked(raw, i, part, line, marks, &mut out);
                }
                match stop {
                    Some(at) => {
                        inside = None;
                        i += at + end.len();
                    }
                    None => break,
                }
                continue;
            }
            // (`--[[` before `--`)
            if let Some((open, end)) = syntax.block.iter().find(|(o, _)| rest.starts_with(o)) {
                inside = Some((end, true));
                i += open.len();
                continue;
            }
            if let Some(open) = syntax.line.iter().find(|o| starts(rest, o)) {
                // `#` in `a#b`, `'` in a word: only at the start of a word
                let word = raw[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
                if !(word && open.len() == 1) {
                    marked(
                        raw,
                        i + open.len(),
                        &rest[open.len()..],
                        line,
                        marks,
                        &mut out,
                    );
                    break;
                }
            }
            if syntax.triple {
                if let Some(q) = ["\"\"\"", "'''"].into_iter().find(|q| rest.starts_with(q)) {
                    inside = Some((q, false));
                    i += 3;
                    continue;
                }
            }
            let c = rest.chars().next().unwrap_or(' ');
            i += c.len_utf8();
            if syntax.quotes.contains(c) {
                // to the end of the string; an apostrophe that starts none
                // (a Rust lifetime) is left as it is
                if let Some(len) = string_len(&raw[i..], c) {
                    i += len;
                }
            }
        }
    }
    out
}

fn starts(s: &str, mark: &str) -> bool {
    s.get(..mark.len())
        .is_some_and(|h| h.eq_ignore_ascii_case(mark))
}

/// The length of the string that starts before `s`, with its closing quote.
fn string_len(s: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some(i + 1);
        }
    }
    None
}

/// Adds the marks in `part`, a comment (or a line of one) that starts at
/// byte `from` of line `raw`.
fn marked(
    raw: &str,
    from: usize,
    part: &str,
    line: usize,
    marks: &[String],
    out: &mut Vec<Comment>,
) {
    let mut at = 0;
    while at < part.len() {
        // the first mark that is a word of its own
        let Some((pos, mark)) = marks
            .iter()
            .filter(|m| !m.is_empty())
            .filter_map(|m| find_word(part, at, m).map(|p| (p, m)))
            .min_by_key(|(p, _)| *p)
        else {
            return;
        };
        let after = &part[pos + mark.len()..];
        let first = !part[..pos].contains(|c: char| c.is_alphanumeric());
        if first || after.starts_with([':', '(']) {
            // to the next one on the line
            let (who, text) = details(after);
            out.push(Comment {
                line,
                col: raw[..from + pos].chars().count(),
                mark: mark.clone(),
                who,
                text,
            });
            return;
        }
        at = pos + mark.len();
    }
}

fn find_word(s: &str, from: usize, word: &str) -> Option<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    s[from..]
        .match_indices(word)
        .map(|(i, _)| i + from)
        .find(|&i| {
            !s[..i].chars().next_back().is_some_and(part)
                && !s[i + word.len()..].chars().next().is_some_and(part)
        })
}

/// `(mia): text` after a mark.
fn details(after: &str) -> (Option<String>, String) {
    let mut rest = after;
    let mut who = None;
    if let Some(r) = after.strip_prefix('(') {
        if let Some(end) = r.find(')') {
            who = Some(r[..end].trim().to_string()).filter(|w| !w.is_empty());
            rest = &r[end + 1..];
        }
    }
    let text = rest
        .trim_start_matches([':', '-', '!', ' ', '\t'])
        .trim_end()
        .to_string();
    (who, text)
}

/// A line of a note that starts with a mark ("TODO call Mia", as in
/// Logseq and Org mode): the mark's column, the mark and the text.
pub fn note_line(line: &str, marks: &[String]) -> Option<(usize, String, String)> {
    let start = line.trim_start_matches([' ', '\t', '>', '-', '*', '+', '#']);
    let mark = marks.iter().find(|m| {
        !m.is_empty()
            && start.starts_with(m.as_str())
            && start[m.len()..].starts_with([':', ' ', '('])
    })?;
    let (_, text) = details(&start[mark.len()..]);
    (!text.is_empty()).then(|| {
        (
            line[..line.len() - start.len()].chars().count(),
            mark.clone(),
            text,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks() -> Vec<String> {
        DEFAULT_MARKS.split(", ").map(str::to_string).collect()
    }

    fn found(name: &str, text: &str) -> Vec<(usize, String, String)> {
        scan(text, &syntax_of(name).unwrap(), &marks())
            .into_iter()
            .map(|c| (c.line, c.mark, c.text))
            .collect()
    }

    #[test]
    fn comments_only() {
        let rs = "let a = \"// TODO no\";\nfn f<'a>() {} // TODO: yes\nlet TODO = 1;\n/* one\n * FIXME two */ let x = 'c'; // see the TODO list\nx(); // and HACK: three\n";
        assert_eq!(
            found("a.rs", rs),
            vec![
                (1, "TODO".into(), "yes".into()),
                (4, "FIXME".into(), "two".into()),
                (5, "HACK".into(), "three".into()),
            ]
        );
        assert_eq!(
            found("a.py", "\"\"\"\n# TODO no\n\"\"\"\nx = '#' # TODO yes\n"),
            vec![(3, "TODO".into(), "yes".into())]
        );
        assert_eq!(found("a.sql", "-- TODO x\n").len(), 1);
        assert_eq!(found("a.lua", "--[[ TODO x\nBUG y ]]\n").len(), 2);
        assert_eq!(found("a.html", "<p>TODO</p><!-- TODO: x -->").len(), 1);
        assert_eq!(found("a.html", "<!-- TODO: x -->")[0].2, "x");
        assert_eq!(found("a.bat", "REM TODO x\r\n")[0].2, "x");
        assert_eq!(found("Makefile", "# TODO x").len(), 1);
        assert!(syntax_of("a.png").is_none());
        assert!(syntax_of("a.json").is_none());
        // unfinished strings and marks at the very end
        assert_eq!(found("a.c", "it's // TODO").len(), 1);
        assert!(found("a.c", "// TODOS and MYTODO").is_empty());
    }

    #[test]
    fn who_and_where() {
        let c = scan("é(); // TODO(mia): call", &C, &marks());
        assert_eq!((c[0].col, c[0].who.as_deref()), (8, Some("mia")));
        assert_eq!(c[0].text, "call");
        assert_eq!(
            note_line("- TODO call Mia", &marks()),
            Some((2, "TODO".into(), "call Mia".into()))
        );
        assert_eq!(note_line("# TODO", &marks()), None);
        assert_eq!(note_line("TODOs are here", &marks()), None);
    }
}
