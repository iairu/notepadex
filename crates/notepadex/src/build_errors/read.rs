//! Reads the errors out of what a compiler, a linter or a test run prints:
//! line by line, in the forms the usual tools have, or in the form a
//! task's own `problem_matcher` (VS Code's `problemMatcher`) describes.

use fancy_regex::Regex;
use serde_json::Value;
use std::sync::{Arc, LazyLock};

type Captures<'a> = fancy_regex::Captures<'a, str>;

/// More are not kept: nobody looks at them.
const MAX_FOUND: usize = 5000;
/// Lines between an error's message and its place.
const HEAD_LINES: u8 = 3;
/// Longer lines (bytes) are not messages.
const MAX_LINE: usize = 4000;
/// Notes kept with an error.
const MAX_NOTES: u8 = 6;

pub const ERROR: u8 = 1;
pub const WARNING: u8 = 2;
pub const INFO: u8 = 3;

/// What a tool counts its columns in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Unit {
    #[default]
    Chars,
    Utf16,
    /// Bytes, or, as gcc has it, places on the screen with tabs of 8.
    Bytes,
    /// Characters after the line's indentation.
    AfterIndent,
}

/// An error as a tool printed it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    /// The path as written, and the folder `make` was in.
    pub path: String,
    pub dir: Option<String>,
    /// From 1.
    pub line: usize,
    pub column: Option<usize>,
    pub unit: Unit,
    /// Line and column after its last character.
    pub end: Option<(usize, usize)>,
    /// How many characters the tool underlined; `usize::MAX`: the rest of
    /// the line.
    pub len: Option<usize>,
    /// 1 error, 2 warning, 3 information.
    pub severity: u8,
    pub message: String,
    pub code: Option<String>,
    /// Cargo names files from the folder of the workspace.
    pub cargo: bool,
}

// ---- a task's own form --------------------------------------------------------

/// One line of a form: what its groups are.
#[derive(Debug, Clone)]
struct Pattern {
    re: Regex,
    file: Option<usize>,
    location: Option<usize>,
    line: Option<usize>,
    column: Option<usize>,
    end_line: Option<usize>,
    end_column: Option<usize>,
    severity: Option<usize>,
    code: Option<usize>,
    message: Option<usize>,
    again: bool,
}

#[derive(Debug, Clone)]
struct Form {
    patterns: Vec<Pattern>,
    severity: u8,
    /// The folder its paths are in.
    dir: Option<String>,
}

/// What to look for in a task's output.
#[derive(Debug, Clone)]
pub struct Rules {
    /// The forms known here.
    known: bool,
    forms: Vec<Form>,
    /// A task that goes on running starts over at such a line, and is
    /// done for now at such a one.
    begins: Option<Regex>,
    ends: Option<Regex>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            known: true,
            forms: Vec::new(),
            begins: None,
            ends: None,
        }
    }
}

impl Rules {
    /// From a task's `problem_matcher`: nothing said, the known forms; an
    /// empty list, none; names (`"$tsc"`), the known forms; objects, the
    /// forms they describe. Or what is wrong with it.
    pub fn new(matcher: &Value) -> Result<Rules, String> {
        let one = std::slice::from_ref(matcher);
        let list = match matcher {
            Value::Null => return Ok(Rules::default()),
            Value::Array(list) => &list[..],
            _ => one,
        };
        let mut rules = Rules {
            known: false,
            ..Rules::default()
        };
        for m in list {
            if m.is_string() {
                rules.known = true;
                rules.watch(m.as_str() == Some("$tsc-watch"));
                continue;
            }
            rules.watch(m["base"] == "$tsc-watch");
            let background = &m["background"];
            for (key, to) in [
                ("beginsPattern", &mut rules.begins),
                ("endsPattern", &mut rules.ends),
            ] {
                let p = &background[key];
                if let Some(p) = p.as_str().or_else(|| p["regexp"].as_str()) {
                    *to = Some(regex(p)?);
                }
            }
            let pattern = &m["pattern"];
            let patterns = match pattern {
                Value::Object(_) => std::slice::from_ref(pattern),
                Value::Array(list) if list.iter().all(Value::is_object) => &list[..],
                _ => {
                    rules.known = true;
                    continue;
                }
            };
            if patterns.is_empty() {
                continue;
            }
            let location = &m["fileLocation"];
            rules.forms.push(Form {
                patterns: patterns
                    .iter()
                    .map(pattern_of)
                    .collect::<Result<_, String>>()?,
                severity: severity_of(m["severity"].as_str().unwrap_or("error")),
                dir: location[1].as_str().map(str::to_string),
            });
        }
        Ok(rules)
    }

    fn watch(&mut self, tsc: bool) {
        if tsc && self.ends.is_none() {
            self.ends = regex(r"Found \d+ errors?\. Watching for file changes").ok();
        }
    }

    /// Whether the task tells when it is done for now.
    pub fn tells_end(&self) -> bool {
        self.ends.is_some()
    }

    fn nothing(&self) -> bool {
        !self.known && self.forms.is_empty() && self.ends.is_none()
    }
}

fn regex(p: &str) -> Result<Regex, String> {
    Regex::new(p).map_err(|e| format!("problem matcher: {e}"))
}

fn pattern_of(v: &Value) -> Result<Pattern, String> {
    let re = v["regexp"]
        .as_str()
        .ok_or("a pattern of the problem matcher has no \"regexp\"")?;
    let group = |k: &str| v[k].as_u64().map(|n| n as usize);
    // VS Code's defaults, when no group is named
    let named = ["file", "line", "location", "message", "column", "code"]
        .iter()
        .any(|k| v.get(*k).is_some());
    let or = |k: &str, default: usize| group(k).or((!named).then_some(default));
    Ok(Pattern {
        re: regex(re)?,
        file: or("file", 1),
        location: group("location"),
        line: or("line", 2),
        column: or("column", 3),
        end_line: group("endLine"),
        end_column: group("endColumn"),
        severity: group("severity"),
        code: group("code"),
        message: or("message", 0),
        again: v["loop"].as_bool().unwrap_or(false),
    })
}

fn severity_of(s: &str) -> u8 {
    let s = s.to_ascii_lowercase();
    match s.as_str() {
        "w" | "warn" => WARNING,
        "i" | "info" | "information" | "note" | "remark" | "hint" | "help" | "suggestion"
        | "message" | "style" => INFO,
        s if s.starts_with("warning") => WARNING,
        _ => ERROR,
    }
}

// ---- the known forms ------------------------------------------------------------

/// A file name in a line: no quotes, no colon but a drive's.
const PATH: &str =
    r#"((?:[A-Za-z]:(?=[\\/]))?[^\s:"'<>|()\[\]](?:[^:"<>|()\[\]]*[^\s:"<>|()\[\]])?)"#;

macro_rules! patterns {
    ($($name:ident = $re:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(&$re.replace("PATH", PATH)).expect("regex")
        });)*
    };
}

patterns! {
    // a tool that watches files starts over: tsc, cargo-watch, watchexec
    RESTART = r"(?:Starting (?:incremental )?compilation|^\[Running '.*'\]$)";
    ENTERING = r"^(?:\S*make(?:\.exe)?(?:\[\d+\])?|ninja): Entering directory [`'](.+)'$";
    LEAVING = r"^\S*make(?:\.exe)?(?:\[\d+\])?: Leaving directory ";
    // rustc, and Ruff's full form
    HEAD = r"^(error|warning|note|help)(?:\[([\w:-]+)\])?: (.+)$";
    RUFF_HEAD = r"^([A-Z]{1,4}\d{2,5}|invalid-syntax:) (?:\[\*\] )?(.+)$";
    ARROW = r"^\s*(?:-->|╭─\[?) ?(.+?):(\d+):(\d+)\]?$";
    GUTTER_TEXT = r"^\s*(\d+) ?[|│]";
    GUTTER_MARK = r"^\s*[|│]([^\^]*)(\^[\^~]*)(.*)$";
    BARE_MARK = r"^([\s~]*?)(\^[\^~]*|~+)\s*$";
    NOTE = r"^\s*= (?:note|help): (.+)$";
    // thread 'main' panicked at src/main.rs:2:5:
    PANIC = r"^thread '.*'(?: \(\d+\))? panicked at (?:'(.*)', )?PATH:(\d+):(\d+):?$";
    // esbuild and Vite
    ESBUILD_HEAD = r"^\s*[✘▲X] \[(ERROR|WARNING)\] (.+)$";
    ESBUILD_PLACE = r"^\s+PATH:(\d+):(\d+):$";
    // gcc, clang, javac, mypy, swiftc, zig, ghc...
    GCC = r"(?i)^\s*(?:\d+>\s*)?PATH:(\d+)(?:[:.](\d+))?(?:-\d+(?::\d+)?)?:\s*(?:(?:fatal|internal compiler|syntax|type) )?(error|warning|note|info|remark|style)\b(?:\[([^\]]+)\])?:?\s*(.*)$";
    GCC_CODE = r"\s\[(-W[^\]]+|[a-z][\w.-]*)\]$";
    LINKER = r"^(?:\S+: )?PATH:(\d+): (undefined reference to .+)$";
    TSC = r"^PATH:(\d+):(\d+) - (error|warning|suggestion|message) (TS\d+): (.*)$";
    // MSVC, csc and other compilers of MSBuild, tsc in a pipe
    MSVC = r"(?i)^\s*(?:\d+>\s*)?PATH\((\d+)(?:,(\d+))?(?:,(\d+),(\d+))?\)\s?: (?:\w+ )?(error|warning|note|info)(?: ([A-Z]+-?\d+))?\s?: (.*)$";
    PROJECT = r"\s\[[^\]]+proj(?:::[^\]]*)?\]$";
    GO = r"^(?:vet: )?PATH:(\d+):(\d+): (\S.*)$";
    GO_TEST = r"^\s+(\S+_test\.go):(\d+): (.*)$";
    // flake8, Ruff, pycodestyle, golangci-lint...
    LINT = r"^PATH:(\d+):(\d+):? ([A-Z]{1,4}\d{2,5})\b:? ?(.*)$";
    // ESLint: the file, then its messages
    LINTED = r"^(?:[A-Za-z]:[\\/]|[\\/]|[\w@.-]+[\\/])\S*\.\w+$";
    ESLINT = r"^\s+(\d+):(\d+)\s+(error|warning)\s+(.+?)(?:\s{2,}(\S+))?$";
    FRAME = r#"^\s*File "([^"]+)", line (\d+)(?:, in .*)?$"#;
    RAISED = r"^([A-Za-z_][\w.]*)(?:: (.*))?$";
    PYTEST = r"^PATH:(\d+): (\w*(?:Error|Exception|Failed|Exit)\b.*)$";
    PY_WARNING = r"^PATH:(\d+): (\w*Warning: .*)$";
    ASSERTED = r"^E\s{3,}(\S.*)$";
    KOTLIN = r"^([ew]): (?:file://)?PATH:(?: ?\()?(\d+)(?::|, )(\d+)\)?:? (.*)$";
    MAVEN = r"^\[(ERROR|WARNING)\] PATH:\[(\d+),(\d+)\] (.*)$";
    NODE = r"^(?:file://)?PATH:(\d+)$";
    THROWN = r"^(?:Uncaught )?(\w*(?:Error|Exception)(?: \[\w+\])?: .+)$";
    PHP = r"^(?:PHP )?(Parse error|Fatal error|Warning|Notice|Deprecated): +(.+) in (\S.*) on line (\d+)$";
    PERL = r"^(.+) at (\S+\.(?:pl|pm|t)) line (\d+)\.$";
    BASH = r"^PATH: line (\d+): (.+)$";
    RUBY = r"^PATH:(\d+):in .+?: (.+)$";
    MAKE = r"^(\S+):(\d+): \*\*\* (.+)$";
    CMAKE = r"^CMake (Error|Warning)(?: \(dev\))? at PATH:(\d+)(?: \(.+\))?:$";
}

/// A message whose place comes next.
#[derive(Debug, Clone, PartialEq)]
struct Head {
    /// 0: it explains the error before.
    severity: u8,
    message: String,
    code: Option<String>,
    from: Tool,
    lines: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Rust,
    Ruff,
    Esbuild,
}

/// The lines that belong to the error found last.
#[derive(Debug, Clone, Default)]
struct Under {
    /// The line above was the error's line of the file.
    at_text: bool,
    marked: bool,
    /// Its message is on the next line.
    waits: bool,
    /// Indented lines go on with the message (tsc).
    goes_on: bool,
    notes: u8,
}

/// Reads output line by line.
#[derive(Debug, Clone, Default)]
pub struct Reader {
    rules: Arc<Rules>,
    pub found: Vec<Found>,
    /// The task said that it is done for now.
    pub ended: bool,
    /// How often it started over.
    pub rounds: u32,
    head: Option<Head>,
    under: Option<Under>,
    dirs: Vec<String>,
    /// ESLint's file.
    linted: Option<String>,
    /// A Python traceback's places, and the mark under the last one.
    frames: Vec<(String, usize)>,
    frame_mark: Option<(usize, usize)>,
    /// pytest's `E   assert ...`.
    asserted: Option<String>,
    /// Node's place of an error, its column, and the lines since.
    node: Option<(String, usize, Option<usize>, u8)>,
    /// How far each form of the task got, and what its lines said.
    partial: Vec<(usize, Found)>,
}

fn text(c: &Captures, i: usize) -> String {
    c.get(i).map_or(String::new(), |m| m.as_str().to_string())
}

fn number(c: &Captures, i: usize) -> Option<usize> {
    c.get(i)?.as_str().parse().ok()
}

fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn has(re: &Regex, l: &str) -> bool {
    re.is_match(l).unwrap_or(false)
}

fn groups<'a>(re: &Regex, l: &'a str) -> Option<Captures<'a>> {
    re.captures(l).ok().flatten()
}

fn is_python_lib(path: &str) -> bool {
    path.starts_with('<')
        || ["site-packages", "dist-packages", "lib/python", "\\Lib\\"]
            .iter()
            .any(|p| path.contains(p))
}

impl Reader {
    pub fn new(rules: Arc<Rules>) -> Reader {
        Reader {
            partial: vec![Default::default(); rules.forms.len()],
            rules,
            ..Default::default()
        }
    }

    /// The task starts over.
    fn restart(&mut self) {
        *self = Reader {
            rounds: self.rounds + 1,
            dirs: std::mem::take(&mut self.dirs),
            ..Reader::new(self.rules.clone())
        };
    }

    pub fn push(&mut self, line: &str) {
        if self.rules.nothing() {
            return;
        }
        let l = line.trim_end();
        if l.len() > MAX_LINE {
            return;
        }
        let begins = |re: &Option<Regex>| re.as_ref().is_some_and(|re| has(re, l));
        if begins(&self.rules.begins) || self.rules.known && has(&RESTART, l) {
            self.restart();
            return;
        }
        if begins(&self.rules.ends) {
            self.ended = true;
        }
        if self.found.len() >= MAX_FOUND {
            return;
        }
        for i in 0..self.rules.forms.len() {
            self.own_form(i, l);
        }
        if self.rules.known {
            self.known_forms(l);
        }
    }

    fn add(&mut self, f: Found, under: Under) {
        self.found.push(Found {
            dir: self.dirs.last().cloned(),
            ..f
        });
        self.head = None;
        self.under = Some(under);
    }

    // ----- a form of the task ----------------------------------------------------

    fn own_form(&mut self, i: usize, l: &str) {
        let rules = self.rules.clone();
        let form = &rules.forms[i];
        let (mut at, mut so_far) = std::mem::take(&mut self.partial[i]);
        let mut m = groups(&form.patterns[at].re, l);
        if m.is_none() && at > 0 {
            // it may be the start of another
            (at, so_far) = Default::default();
            m = groups(&form.patterns[0].re, l);
        }
        let Some(c) = m else { return };
        let p = &form.patterns[at];
        let get = |g: Option<usize>| g.map(|g| text(&c, g)).and_then(some);
        let num = |g: Option<usize>| g.and_then(|g| number(&c, g));
        let mut f = so_far;
        if let Some(path) = get(p.file) {
            f.path = path;
        }
        if let Some(place) = get(p.location) {
            // line, line,column or line,column,endLine,endColumn
            let n: Vec<usize> = place
                .split([',', ':', '.'])
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            f.line = n.first().copied().unwrap_or(0);
            f.column = n.get(1).copied();
            f.end = n.get(2).copied().zip(n.get(3).copied());
        }
        if let Some(n) = num(p.line) {
            f.line = n;
        }
        f.column = num(p.column).or(f.column);
        if let Some(column) = num(p.end_column) {
            f.end = Some((num(p.end_line).unwrap_or(f.line), column));
        }
        if let Some(s) = get(p.severity) {
            f.severity = severity_of(&s);
        }
        f.code = get(p.code).or(f.code);
        if let Some(m) = get(p.message) {
            f.message = m.trim().to_string();
        }
        if at + 1 < form.patterns.len() {
            self.partial[i] = (at + 1, f);
            return;
        }
        if p.again && at > 0 {
            self.partial[i] = (at, f.clone());
        }
        if f.path.is_empty() || f.line == 0 {
            return;
        }
        if f.severity == 0 {
            f.severity = form.severity;
        }
        self.add(f, Under::default());
        if form.dir.is_some() {
            self.found.last_mut().expect("just added").dir = form.dir.clone();
        }
        self.under = None;
    }

    // ----- the known forms ---------------------------------------------------------

    /// Lines about the error found last: whether `l` was one.
    fn belongs(&mut self, l: &str) -> bool {
        let Some(mut u) = self.under.take() else {
            return false;
        };
        let Some(f) = self.found.last_mut() else {
            return false;
        };
        if u.waits {
            if l.is_empty() {
                self.under = Some(u);
                return true;
            }
            f.message = l.trim().to_string();
            u.waits = false;
            self.under = Some(u);
            return true;
        }
        if l.is_empty() {
            return true;
        }
        let mut say = |f: &mut Found, text: &str| {
            if u.notes < MAX_NOTES {
                u.notes += 1;
                f.message.push('\n');
                f.message.push_str(text);
            }
        };
        let mut ours = true;
        if let Some(c) = groups(&GUTTER_TEXT, l) {
            u.at_text = number(&c, 1) == Some(f.line);
        } else if let Some(c) = groups(&GUTTER_MARK, l) {
            if u.at_text && !u.marked {
                u.marked = true;
                // a mark that goes on in the next lines: `_____^`
                f.len = Some(match text(&c, 1).ends_with('_') {
                    true => usize::MAX,
                    false => text(&c, 2).chars().count(),
                });
                let label = text(&c, 3);
                let label = label.trim();
                if !label.is_empty() && !label.starts_with(['|', '-', '_', '^']) {
                    say(f, label);
                }
            }
            u.at_text = false;
        } else if let Some(c) = groups(&NOTE, l) {
            let note = text(&c, 1);
            if !note.contains("on by default") {
                say(f, &note);
            }
        } else if l.trim_start().starts_with(['|', '│', '=', '.', ':']) {
            // the frame of the lines shown
        } else if let Some(c) = groups(&BARE_MARK, l).filter(|_| !u.marked) {
            u.marked = true;
            f.len = Some(text(&c, 2).chars().count());
            if f.column.is_none() {
                f.column = Some(text(&c, 1).chars().count() + 1);
                f.unit = Unit::Chars;
            }
        } else if u.goes_on && l.starts_with("  ") {
            say(f, l.trim());
        } else {
            ours = false;
        }
        u.goes_on &= ours;
        self.under = Some(u);
        ours
    }

    /// `message` explains the error before it.
    fn explain(&mut self, path: &str, line: usize, message: &str) {
        if let Some(f) = self.found.last_mut() {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            f.message
                .push_str(&format!("\n  {name}:{line}: {}", message.trim()));
        }
    }

    fn known_forms(&mut self, l: &str) {
        if self.belongs(l) {
            return;
        }
        if let Some(h) = &mut self.head {
            h.lines += 1;
            if h.lines > HEAD_LINES {
                self.head = None;
            }
        }
        if let Some(n) = &mut self.node {
            n.3 += 1;
            if n.3 > 8 {
                self.node = None;
            }
        }
        if l.is_empty() {
            self.linted = None;
            return;
        }
        if self.python(l) {
            return;
        }
        if l.contains("ing directory ") {
            if let Some(c) = groups(&ENTERING, l) {
                self.dirs.push(text(&c, 1));
            } else if has(&LEAVING, l) {
                self.dirs.pop();
            }
            return;
        }
        if self.heads(l) || self.places(l) {
            return;
        }
        if has(&LINTED, l) {
            self.linted = Some(l.to_string());
        }
    }

    /// A message whose place comes on a later line, and that line.
    fn heads(&mut self, l: &str) -> bool {
        let mut head = |severity, message, code, from| {
            self.head = Some(Head {
                severity,
                message,
                code,
                from,
                lines: 0,
            });
        };
        if let Some(c) = groups(&HEAD, l) {
            let severity = match c.get(1).map(|m| m.as_str()) {
                Some("error") => ERROR,
                Some("warning") => WARNING,
                _ => 0,
            };
            head(severity, text(&c, 3), some(text(&c, 2)), Tool::Rust);
            return true;
        }
        if let Some(c) = groups(&ESBUILD_HEAD, l) {
            let severity = severity_of(&text(&c, 1));
            head(severity, text(&c, 2), None, Tool::Esbuild);
            return true;
        }
        if let Some(c) = groups(&RUFF_HEAD, l) {
            let code = text(&c, 1);
            let bad = code.starts_with(['F', 'i']) || code.starts_with("E9");
            let severity = if bad { ERROR } else { WARNING };
            let code = code.trim_end_matches(':').to_string();
            head(severity, text(&c, 2), Some(code), Tool::Ruff);
            return true;
        }
        let place = match self.head.as_ref().map(|h| h.from) {
            Some(Tool::Esbuild) => groups(&ESBUILD_PLACE, l),
            Some(_) => groups(&ARROW, l),
            None => None,
        };
        let (Some(c), Some(h)) = (place, self.head.clone()) else {
            return false;
        };
        let (path, line) = (text(&c, 1), number(&c, 2).unwrap_or(1));
        if h.severity == 0 {
            self.head = None;
            self.explain(&path, line, &h.message);
            return true;
        }
        let esbuild = h.from == Tool::Esbuild;
        self.add(
            Found {
                path,
                line,
                // esbuild counts from 0
                column: number(&c, 3).map(|n| n + esbuild as usize),
                unit: if esbuild { Unit::Bytes } else { Unit::Chars },
                severity: h.severity,
                message: h.message,
                code: h.code,
                cargo: h.from == Tool::Rust,
                ..Default::default()
            },
            Under::default(),
        );
        true
    }

    /// Python's tracebacks, and pytest's reason.
    fn python(&mut self, l: &str) -> bool {
        if let Some(c) = groups(&FRAME, l) {
            self.frames.push((text(&c, 1), number(&c, 2).unwrap_or(1)));
            self.frame_mark = None;
            return true;
        }
        if let Some(c) = groups(&ASSERTED, l) {
            self.asserted.get_or_insert(text(&c, 1));
            return true;
        }
        if self.frames.is_empty() {
            return false;
        }
        if l.starts_with([' ', '\t']) {
            // the line of the file, and the mark under it
            if let Some(c) = groups(&BARE_MARK, l) {
                let before = text(&c, 1).chars().count().saturating_sub(4);
                self.frame_mark = Some((before + 1, text(&c, 2).chars().count()));
            }
            return true;
        }
        let frames = std::mem::take(&mut self.frames);
        let mark = self.frame_mark.take();
        let Some(c) = groups(&RAISED, l) else {
            return false;
        };
        let last = frames.len() - 1;
        let i = frames
            .iter()
            .rposition(|(p, _)| !is_python_lib(p))
            .unwrap_or(last);
        let (path, line) = frames[i].clone();
        let mark = mark.filter(|_| i == last);
        let warning = c.get(1).is_some_and(|m| m.as_str().ends_with("Warning"));
        self.add(
            Found {
                path,
                line,
                column: mark.map(|m| m.0),
                len: mark.map(|m| m.1),
                unit: Unit::AfterIndent,
                severity: if warning { WARNING } else { ERROR },
                message: l.to_string(),
                ..Default::default()
            },
            Under::default(),
        );
        self.under = None;
        true
    }

    /// A line with the place and the message.
    fn places(&mut self, l: &str) -> bool {
        // Node: the place, the line, a mark, then the error
        if let Some((path, line, column, _)) = self.node.clone() {
            if let Some(c) = groups(&THROWN, l) {
                self.node = None;
                self.add(
                    Found {
                        path,
                        line,
                        column,
                        severity: ERROR,
                        message: text(&c, 1),
                        ..Default::default()
                    },
                    Under::default(),
                );
                self.under = None;
                return true;
            }
            if let Some(c) = groups(&BARE_MARK, l) {
                let column = text(&c, 1).chars().count() + 1;
                self.node.as_mut().expect("just seen").2 = Some(column);
                return true;
            }
        }
        // the others all have a number
        if !l.bytes().any(|b| b.is_ascii_digit()) {
            return false;
        }
        let place = |c: &Captures, path: usize, severity: u8, message: String| Found {
            path: text(c, path),
            line: number(c, path + 1).unwrap_or(1),
            severity,
            message,
            ..Default::default()
        };
        if let Some(c) = groups(&PANIC, l) {
            let said = text(&c, 1);
            let waits = said.is_empty();
            let mut f = place(&c, 2, ERROR, said);
            f.column = number(&c, 4);
            f.cargo = true;
            let under = Under {
                waits,
                ..Default::default()
            };
            self.add(f, under);
            return true;
        }
        if let Some(c) = groups(&ESLINT, l) {
            if let Some(path) = self.linted.clone() {
                self.add(
                    Found {
                        path,
                        line: number(&c, 1).unwrap_or(1),
                        column: number(&c, 2),
                        unit: Unit::Utf16,
                        severity: severity_of(&text(&c, 3)),
                        message: text(&c, 4),
                        code: some(text(&c, 5)),
                        ..Default::default()
                    },
                    Under::default(),
                );
                self.under = None;
                return true;
            }
        }
        if let Some(c) = groups(&TSC, l) {
            let mut f = place(&c, 1, severity_of(&text(&c, 4)), text(&c, 6));
            f.column = number(&c, 3);
            f.unit = Unit::Utf16;
            f.code = some(text(&c, 5));
            let goes_on = true;
            self.add(
                f,
                Under {
                    goes_on,
                    ..Default::default()
                },
            );
            return true;
        }
        if let Some(c) = groups(&KOTLIN, l) {
            let mut f = place(&c, 2, severity_of(&text(&c, 1)), text(&c, 5));
            f.column = number(&c, 4);
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&GCC, l) {
            let said = text(&c, 4).to_ascii_lowercase();
            let mut message = text(&c, 6);
            if said == "note" {
                self.explain(&text(&c, 1), number(&c, 2).unwrap_or(1), &message);
                return true;
            }
            let mut code = some(text(&c, 5));
            if let Some(w) = groups(&GCC_CODE, &message) {
                code = some(text(&w, 1));
                let at = w.get(0).map_or(message.len(), |m| m.start());
                message.truncate(at);
            }
            // ghc: a code, and the message under it
            let waits = message.is_empty() || message.starts_with("[GHC-");
            if waits && !message.is_empty() {
                code = some(message.trim_matches(['[', ']']).to_string());
            }
            let mut f = place(&c, 1, severity_of(&said), message);
            f.column = number(&c, 3);
            f.unit = Unit::Bytes;
            f.code = code;
            let under = Under {
                waits,
                ..Default::default()
            };
            self.add(f, under);
            return true;
        }
        if let Some(c) = groups(&MSVC, l) {
            let mut message = text(&c, 8);
            if let Some(m) = PROJECT.find(&message).ok().flatten() {
                let at = m.start();
                message.truncate(at);
            }
            let said = text(&c, 6).to_ascii_lowercase();
            if said == "note" {
                self.explain(&text(&c, 1), number(&c, 2).unwrap_or(1), &message);
                return true;
            }
            let mut f = place(&c, 1, severity_of(&said), message);
            f.column = number(&c, 3);
            f.unit = Unit::Utf16;
            f.end = number(&c, 4).zip(number(&c, 5));
            f.code = some(text(&c, 7));
            let goes_on = f.code.as_deref().is_some_and(|c| c.starts_with("TS"));
            self.add(
                f,
                Under {
                    goes_on,
                    ..Default::default()
                },
            );
            return true;
        }
        if let Some(c) = groups(&LINT, l) {
            let mut f = place(&c, 1, WARNING, text(&c, 5));
            let code = text(&c, 4);
            if code.starts_with('F') || code.starts_with("E9") {
                f.severity = ERROR;
            }
            f.column = number(&c, 3);
            f.code = Some(code);
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&GO, l).filter(|c| text(c, 1).ends_with(".go")) {
            let mut f = place(&c, 1, ERROR, text(&c, 4));
            f.column = number(&c, 3);
            f.unit = Unit::Bytes;
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&MAVEN, l) {
            let mut f = place(&c, 2, severity_of(&text(&c, 1)), text(&c, 5));
            f.column = number(&c, 4);
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&CMAKE, l) {
            let f = place(&c, 2, severity_of(&text(&c, 1)), String::new());
            let waits = true;
            self.add(
                f,
                Under {
                    waits,
                    ..Default::default()
                },
            );
            return true;
        }
        if let Some(c) = groups(&PHP, l) {
            let severity = match text(&c, 1).contains("error") {
                true => ERROR,
                false => WARNING,
            };
            let f = place(&c, 3, severity, text(&c, 2));
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&PERL, l) {
            let f = place(&c, 2, ERROR, text(&c, 1));
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&PYTEST, l).filter(|c| text(c, 1).ends_with(".py")) {
            let why = self.asserted.take();
            let f = place(&c, 1, ERROR, why.unwrap_or_else(|| text(&c, 3)));
            self.add(f, Under::default());
            return true;
        }
        if let Some(c) = groups(&PY_WARNING, l).filter(|c| text(c, 1).ends_with(".py")) {
            let f = place(&c, 1, WARNING, text(&c, 3));
            self.add(f, Under::default());
            return true;
        }
        for re in [&BASH, &RUBY, &MAKE, &LINKER, &GO_TEST] {
            if let Some(c) = groups(re, l) {
                let f = place(&c, 1, ERROR, text(&c, 3));
                self.add(f, Under::default());
                return true;
            }
        }
        if let Some(c) = groups(&NODE, l) {
            let path = text(&c, 1);
            let ext = path.rsplit('.').next().unwrap_or("");
            if ["js", "mjs", "cjs", "ts", "mts", "cts", "jsx", "tsx"].contains(&ext) {
                self.node = Some((path, number(&c, 2).unwrap_or(1), None, 0));
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn with(rules: Rules, out: &str) -> Vec<Found> {
        let mut r = Reader::new(Arc::new(rules));
        out.lines().for_each(|l| r.push(l));
        r.found
    }

    fn read(out: &str) -> Vec<Found> {
        with(Rules::default(), out)
    }

    /// Path, line, column, length, severity.
    fn at(f: &Found) -> (&str, usize, usize, usize, u8) {
        let n = |v: Option<usize>| v.unwrap_or(0);
        (&f.path, f.line, n(f.column), n(f.len), f.severity)
    }

    #[test]
    fn rust() {
        let out = r#"   Compiling demo v0.1.0 (/p)
error[E0308]: mismatched types
  --> src/main.rs:12:18
   |
12 |     let x: i32 = "one";
   |            ---   ^^^^^ expected `i32`, found `&str`
   |            |
   |            expected due to this
   |
note: a function
  --> src/lib.rs:3:4
   |
3  | fn f() {}
   |    ^

warning: unused variable: `y`
 --> src/main.rs:4:9
  |
4 |     let y = 1;
  |         ^ help: if this is intentional, prefix it with an underscore: `_y`
  |
  = note: `#[warn(unused_variables)]` on by default

error: could not compile `demo` (bin "demo") due to 1 previous error

thread 'tests::adds' (77) panicked at src/lib.rs:9:5:
assertion `left == right` failed
  left: 1
"#;
        let f = read(out);
        assert_eq!(f.len(), 3, "{f:#?}");
        assert_eq!(at(&f[0]), ("src/main.rs", 12, 18, 5, ERROR));
        assert_eq!(f[0].code.as_deref(), Some("E0308"));
        assert_eq!(
            f[0].message,
            "mismatched types\nexpected `i32`, found `&str`\n  lib.rs:3: a function"
        );
        assert_eq!(at(&f[1]), ("src/main.rs", 4, 9, 1, WARNING));
        assert!(!f[1].message.contains("by default"));
        assert_eq!(at(&f[2]), ("src/lib.rs", 9, 5, 0, ERROR));
        assert_eq!(f[2].message, "assertion `left == right` failed");
        assert!(f.iter().all(|f| f.cargo));
    }

    #[test]
    fn c_and_what_looks_like_it() {
        let out = "make[1]: Entering directory '/p/sub'\n\
In file included from a.c:1:\n\
a.c:3:12: error: expected ';' before 'return' [-Wsomething]\n    3 |   int x = 1\n      |            ^\n      |            ;\n\
C:\\p\\b.c:7: warning: old\n\
b.c:7:1: note: here\n\
make[1]: Leaving directory '/p/sub'\n\
/usr/bin/ld: main.c:9: undefined reference to `f'\n\
Makefile:5: *** missing separator.  Stop.\n\
A.java:5: error: ';' expected\n        int x = 1\n                 ^\n\
12:30:45: error at noon\n";
        let f = read(out);
        assert_eq!(at(&f[0]), ("a.c", 3, 12, 1, ERROR));
        assert_eq!(f[0].message, "expected ';' before 'return'");
        assert_eq!(f[0].code.as_deref(), Some("-Wsomething"));
        assert_eq!(f[0].dir.as_deref(), Some("/p/sub"));
        assert_eq!(at(&f[1]), ("C:\\p\\b.c", 7, 0, 0, WARNING));
        assert_eq!(f[1].message, "old\n  b.c:7: here");
        assert_eq!(at(&f[2]), ("main.c", 9, 0, 0, ERROR));
        assert_eq!(f[2].dir, None);
        assert_eq!(at(&f[3]), ("Makefile", 5, 0, 0, ERROR));
        assert_eq!(at(&f[4]), ("A.java", 5, 18, 1, ERROR));
    }

    #[test]
    fn javascript_and_typescript() {
        let out = "src/a.ts(12,7): error TS2322: Type 'string' is not assignable.\n  Because of this.\n\
src/b.ts:3:5 - error TS2304: Cannot find name 'x'.\n\n3     x();\n      ~\n\n\
/p/src/c.js\n  1:10  error    'a' is not defined   no-undef\n  2:1   warning  Unexpected console statement  no-console\n\n\
✘ [ERROR] Could not resolve \"y\"\n\n    src/d.ts:1:18:\n\n\
/p/e.js:2\n  foo();\n  ^\n\nReferenceError: foo is not defined\n    at Object.<anonymous> (/p/e.js:2:3)\n";
        let f = read(out);
        assert_eq!(f.len(), 6, "{f:#?}");
        assert_eq!(at(&f[0]), ("src/a.ts", 12, 7, 0, ERROR));
        assert_eq!(
            f[0].message,
            "Type 'string' is not assignable.\nBecause of this."
        );
        assert_eq!(at(&f[1]), ("src/b.ts", 3, 5, 0, ERROR));
        assert_eq!(at(&f[2]), ("/p/src/c.js", 1, 10, 0, ERROR));
        assert_eq!(f[2].code.as_deref(), Some("no-undef"));
        assert_eq!(at(&f[3]), ("/p/src/c.js", 2, 1, 0, WARNING));
        assert_eq!(at(&f[4]), ("src/d.ts", 1, 19, 0, ERROR));
        assert_eq!(at(&f[5]), ("/p/e.js", 2, 3, 0, ERROR));
        assert_eq!(f[5].message, "ReferenceError: foo is not defined");
    }

    #[test]
    fn python() {
        let out = "Traceback (most recent call last):\n  File \"/p/a.py\", line 9, in <module>\n    f()\n    ~^^\n\
  File \"/usr/lib/python3.12/json/x.py\", line 5, in f\n    raise E\nValueError: bad\n\
  File \"/p/b.py\", line 2\n    x = = 1\n        ^\nSyntaxError: invalid syntax\n\
E   assert 1 == 2\n\ntest_c.py:4: AssertionError\n\
d.py:1:8: F401 [*] `os` imported but unused\n\
F401 [*] `sys` imported but unused\n --> e.py:1:8\n  |\n1 | import sys\n  |        ^^^\n  |\n\
g.py:3: error: Incompatible types  [assignment]\n";
        let f = read(out);
        assert_eq!(f.len(), 6, "{f:#?}");
        assert_eq!(at(&f[0]), ("/p/a.py", 9, 0, 0, ERROR));
        assert_eq!(f[0].message, "ValueError: bad");
        assert_eq!(at(&f[1]), ("/p/b.py", 2, 5, 1, ERROR));
        assert_eq!(f[1].unit, Unit::AfterIndent);
        assert_eq!(at(&f[2]), ("test_c.py", 4, 0, 0, ERROR));
        assert_eq!(f[2].message, "assert 1 == 2");
        assert_eq!(at(&f[3]), ("d.py", 1, 8, 0, ERROR));
        assert_eq!(at(&f[4]), ("e.py", 1, 8, 3, ERROR));
        assert_eq!(at(&f[5]), ("g.py", 3, 0, 0, ERROR));
        assert_eq!(f[5].code.as_deref(), Some("assignment"));
    }

    #[test]
    fn other_tools() {
        let out = "# demo\n./main.go:5:2: undefined: foo\nvet: ./b.go:1:2: bad\n    a_test.go:10: got 1\n\
Program.cs(5,3): error CS0103: The name 'x' does not exist [/p/p.csproj]\n\
1>x.cpp(10): fatal error C1083: Cannot open\n\
e: file:///p/A.kt:5:3 Unresolved reference: x\n\
[ERROR] /p/B.java:[5,10] ';' expected\n\
PHP Parse error:  syntax error in /p/a.php on line 3\n\
a.sh: line 4: foo: command not found\n\
CMake Error at CMakeLists.txt:5 (foo):\n  Unknown CMake command \"foo\".\n\n\
M.hs:5:3: error: [GHC-83865]\n    Couldn't match type\n";
        let f = read(out);
        let all: Vec<_> = f.iter().map(at).collect();
        assert_eq!(
            all,
            [
                ("./main.go", 5, 2, 0, ERROR),
                ("./b.go", 1, 2, 0, ERROR),
                ("a_test.go", 10, 0, 0, ERROR),
                ("Program.cs", 5, 3, 0, ERROR),
                ("x.cpp", 10, 0, 0, ERROR),
                ("/p/A.kt", 5, 3, 0, ERROR),
                ("/p/B.java", 5, 10, 0, ERROR),
                ("/p/a.php", 3, 0, 0, ERROR),
                ("a.sh", 4, 0, 0, ERROR),
                ("CMakeLists.txt", 5, 0, 0, ERROR),
                ("M.hs", 5, 3, 0, ERROR),
            ]
        );
        assert_eq!(f[3].message, "The name 'x' does not exist");
        assert_eq!(f[9].message, "Unknown CMake command \"foo\".");
        assert_eq!(f[10].message, "Couldn't match type");
    }

    #[test]
    fn ordinary_output_has_no_errors() {
        let out = "src/a.rs:10:5:    let error = 1;\nsrc/a.rs:10:let x\n\
[12:30:45] error: 3 files\n    at foo (/p/a.js:3:4)\nServing on http://localhost:8080\n\
warning: unused manifest key\n\n\ntest a ... ok\nmain.go:5:2:\tfoo()\n -> x.rs:1:1\n";
        assert_eq!(read(out), []);
    }

    #[test]
    fn a_task_that_watches_starts_over() {
        let out = "a.ts(1,1): error TS1: x\n[10:00:00] File change detected. Starting incremental compilation...\n\
a.ts(2,1): error TS1: y\n[10:00:01] Found 1 error. Watching for file changes.\n";
        let f = read(out);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].line, 2);
        let rules = Rules::new(&json!("$tsc-watch")).unwrap();
        assert!(rules.tells_end());
        let mut r = Reader::new(Arc::new(rules));
        out.lines().take(3).for_each(|l| r.push(l));
        assert!(!r.ended);
        out.lines().skip(3).for_each(|l| r.push(l));
        assert!(r.ended);
    }

    #[test]
    fn a_form_of_the_task() {
        let one = json!({"severity": "warning", "fileLocation": ["relative", "/p"], "pattern":
            {"regexp": "^(.*)@(\\d+): (.*)$", "file": 1, "line": 2, "message": 3}});
        let out = "a.x@5: hm\na.c:1:1: error: not looked for\n";
        let f = with(Rules::new(&one).unwrap(), out);
        assert_eq!(f.len(), 1);
        assert_eq!(at(&f[0]), ("a.x", 5, 0, 0, WARNING));
        assert_eq!(f[0].dir.as_deref(), Some("/p"));
        // with the known forms too
        let both = Rules::new(&json!(["$gcc", one])).unwrap();
        assert_eq!(with(both, out).len(), 2);
        // the file, then lines of it
        let several = json!([{"pattern": [
            {"regexp": "^== (.*)$", "file": 1},
            {"regexp": "^(\\d+),(\\d+) (\\w+) (.*)$", "line": 1, "column": 2,
             "severity": 3, "message": 4, "loop": true}]}]);
        let f = with(
            Rules::new(&several).unwrap(),
            "== a.x\n1,2 warning one\n3,4 error two\nx\n5,6 error no\n",
        );
        assert_eq!(f.len(), 2);
        assert_eq!(at(&f[0]), ("a.x", 1, 2, 0, WARNING));
        assert_eq!(at(&f[1]), ("a.x", 3, 4, 0, ERROR));
        // none wanted, and one that is wrong
        assert_eq!(
            with(Rules::new(&json!([])).unwrap(), "a.c:1:1: error: x"),
            []
        );
        assert!(Rules::new(&json!({"pattern": {"regexp": "("}})).is_err());
    }
}
