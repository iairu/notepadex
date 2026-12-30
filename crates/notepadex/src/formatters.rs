//! Formatting beyond language servers, as Zed does it: Prettier for the
//! web languages, external formatter commands, and a chain of them.
//!
//! * Settings come from Zed's `settings.json`: `.zed/settings.json` in
//!   the project, then `settings.json` in NotepadEX's settings folder.
//!   Read are `"formatter"`, `"format_on_save"`, `"prettier"` and the
//!   same under `"languages": { "<Language>": { … } }`.
//! * `"formatter"` is `"auto"` (the default), `"language_server"`,
//!   `"prettier"`, `{ "external": { "command": …, "arguments": […] } }`
//!   (with `{buffer_path}`), or a list of those run one after another.
//! * Auto: Prettier for the languages it formats, then the language
//!   server, then a formatter program found on the machine (rustfmt,
//!   gofmt, ruff or black, clang-format, shfmt, stylua, taplo…).
//! * Prettier is the project's own (`node_modules/.bin/prettier`), the
//!   one on `PATH`, or else installed with npm the first time, the way
//!   Zed installs it (with NotepadEX's own Node.js if there is none).
//!   A Prettier config file of the project wins over the editor's
//!   indentation.
//! * Edit > Format Document, Format Selection (Prettier's range, or the
//!   language server's) and Format on Save; File > Save then formats
//!   first.
//! * In a folder that is not trusted no formatter program runs
//!   (crate::trust).

use crate::app::App;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

pub const CMD_FORMAT: i32 = 901_000;
pub const CMD_FORMAT_SELECTION: i32 = 901_001;
pub const CMD_FORMAT_ON_SAVE: i32 = 901_002;
pub const CMD_EDIT_PROJECT_SETTINGS: i32 = 901_003;
pub const CMD_EDIT_GLOBAL_SETTINGS: i32 = 901_004;
pub const CMD_LIST_SETTINGS: i32 = 901_005;

pub fn handles(id: i32) -> bool {
    (CMD_FORMAT..=CMD_LIST_SETTINGS).contains(&id)
}

/// Edit menu: title and command.
pub const MENU: &[(&str, i32)] = &[
    ("Format Document", CMD_FORMAT),
    ("Format Selection", CMD_FORMAT_SELECTION),
    ("Format on Save", CMD_FORMAT_ON_SAVE),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .map(|(t, id)| (format!("Edit: {t}"), *id))
        .chain([
            (
                "Formatter: Edit Project Settings (.zed/settings.json)".to_string(),
                CMD_EDIT_PROJECT_SETTINGS,
            ),
            (
                "Formatter: Edit Global Settings (settings.json)".to_string(),
                CMD_EDIT_GLOBAL_SETTINGS,
            ),
            (
                "Settings: List All Settings (settings.json)".to_string(),
                CMD_LIST_SETTINGS,
            ),
        ])
        // the web app formats with its language servers only
        .filter(|(_, id)| {
            !crate::platform::IS_WEB
                || !matches!(
                    *id,
                    CMD_EDIT_PROJECT_SETTINGS | CMD_EDIT_GLOBAL_SETTINGS | CMD_LIST_SETTINGS
                )
        })
}

/// Seconds a save waits for its formatting (Prettier's first start is
/// slow).
const SAVE_TIMEOUT: f64 = 5.0;

// ---- settings ---------------------------------------------------------------

/// One formatter of `"formatter"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Formatter {
    Auto,
    LanguageServer,
    Prettier,
    External {
        command: String,
        arguments: Vec<String>,
    },
}

/// The formatting settings of one `settings.json`, or of the language
/// level within it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Level {
    pub formatter: Option<Vec<Formatter>>,
    pub format_on_save: Option<bool>,
    /// `"prettier": { "allowed": … }`.
    pub prettier_allowed: Option<bool>,
    /// Prettier's options (`tabWidth`, `singleQuote`, `plugins`…).
    pub prettier: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub top: Level,
    /// By language name (Zed's: "Rust", "JavaScript", "C++"…).
    pub languages: BTreeMap<String, Level>,
}

fn parse_formatter(v: &Value) -> Result<Vec<Formatter>, String> {
    match v {
        Value::String(s) => Ok(vec![match s.as_str() {
            "auto" => Formatter::Auto,
            "language_server" => Formatter::LanguageServer,
            "prettier" => Formatter::Prettier,
            other => return Err(crate::said!("unknown formatter \"{other}\"")),
        }]),
        Value::Array(list) => {
            let mut out = Vec::new();
            for f in list {
                out.extend(parse_formatter(f)?);
            }
            Ok(out)
        }
        Value::Object(o) => {
            if let Some(e) = o.get("external") {
                let command = e
                    .get("command")
                    .and_then(Value::as_str)
                    .ok_or("an external formatter needs a \"command\"")?
                    .to_string();
                let arguments = e
                    .get("arguments")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(vec![Formatter::External { command, arguments }])
            } else if o.contains_key("language_server") {
                Ok(vec![Formatter::LanguageServer])
            } else if o.contains_key("code_actions") {
                // Zed's code actions on format: not run, and not an error
                Ok(Vec::new())
            } else {
                Err("unknown formatter".into())
            }
        }
        _ => Err("\"formatter\" must be a string, an object or a list".into()),
    }
}

fn parse_level(v: &Value) -> Result<Level, String> {
    let mut l = Level::default();
    if let Some(f) = v.get("formatter") {
        l.formatter = Some(parse_formatter(f)?);
    }
    l.format_on_save = match v.get("format_on_save") {
        Some(Value::String(s)) => Some(s != "off"),
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    if let Some(Value::Object(p)) = v.get("prettier") {
        for (k, v) in p {
            if k == "allowed" {
                l.prettier_allowed = v.as_bool();
            } else {
                l.prettier.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(l)
}

/// Reads a Zed `settings.json` (JSONC) for what formatting needs.
pub fn parse_settings(text: &str) -> Result<Settings, String> {
    let stripped = crate::tasks::strip_jsonc(text);
    if stripped.trim().is_empty() {
        return Ok(Settings::default());
    }
    let v: Value = serde_json::from_str(&stripped).map_err(|e| e.to_string())?;
    let mut s = Settings {
        top: parse_level(&v)?,
        languages: BTreeMap::new(),
    };
    if let Some(Value::Object(langs)) = v.get("languages") {
        for (name, l) in langs {
            s.languages.insert(
                name.clone(),
                parse_level(l).map_err(|e| format!("{name}: {e}"))?,
            );
        }
    }
    Ok(s)
}

/// What applies to one language: later files and the language level
/// win.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effective {
    pub formatter: Vec<Formatter>,
    pub format_on_save: Option<bool>,
    pub prettier_allowed: Option<bool>,
    pub prettier: BTreeMap<String, Value>,
}

pub fn effective(files: &[Settings], language: &[&str]) -> Effective {
    let mut e = Effective {
        formatter: vec![Formatter::Auto],
        ..Default::default()
    };
    let mut apply = |l: &Level| {
        if let Some(f) = &l.formatter {
            e.formatter = f.clone();
        }
        if l.format_on_save.is_some() {
            e.format_on_save = l.format_on_save;
        }
        if l.prettier_allowed.is_some() {
            e.prettier_allowed = l.prettier_allowed;
        }
        for (k, v) in &l.prettier {
            e.prettier.insert(k.clone(), v.clone());
        }
    };
    for s in files {
        apply(&s.top);
    }
    for s in files {
        for (name, l) in &s.languages {
            if language.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                apply(l);
            }
        }
    }
    e
}

/// The settings files, global first: NotepadEX's `settings.json`, then
/// the project's `.zed/settings.json`.
fn settings_files(root: Option<&Path>) -> Vec<PathBuf> {
    let mut v = vec![global_settings_file()];
    if let Some(r) = root {
        v.push(r.join(".zed").join("settings.json"));
    }
    v
}

pub fn global_settings_file() -> PathBuf {
    crate::settings_json::global_file()
}

fn read_settings(root: Option<&Path>) -> (Vec<Settings>, Vec<String>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for p in settings_files(root) {
        let Some(text) = crate::drives::read_to_string(&p) else {
            continue;
        };
        match parse_settings(&text) {
            Ok(s) => out.push(s),
            Err(e) => errors.push(format!("{}: {e}", p.display())),
        }
    }
    (out, errors)
}

// ---- languages ----------------------------------------------------------------

/// Zed's name of a grammar's language, for `"languages"`.
pub fn zed_language(grammar: &str) -> &'static str {
    match grammar {
        "rust" => "Rust",
        "python" => "Python",
        "javascript" => "JavaScript",
        "typescript" => "TypeScript",
        "tsx" => "TSX",
        "go" => "Go",
        "c" => "C",
        "cpp" => "C++",
        "css" => "CSS",
        "html" => "HTML",
        "json" => "JSON",
        "jsonc" => "JSONC",
        "markdown" => "Markdown",
        "yaml" => "YAML",
        "bash" => "Shell Script",
        "toml" => "TOML",
        "lua" => "Lua",
        "java" => "Java",
        "ruby" => "Ruby",
        "php" => "PHP",
        "xml" => "XML",
        "csharp" => "C#",
        "swift" => "Swift",
        "zig" => "Zig",
        "scala" => "Scala",
        "sql" => "SQL",
        "kotlin" => "Kotlin",
        "elixir" => "Elixir",
        "haskell" => "Haskell",
        "dart" => "Dart",
        "powershell" => "PowerShell",
        "astro" => "Astro",
        "bicep" => "Bicep",
        "clojure" => "Clojure",
        "dockerfile" => "Dockerfile",
        "elm" => "Elm",
        "fish" => "Fish",
        "fsharp" => "F#",
        "gleam" => "Gleam",
        "glsl" => "GLSL",
        "graphql" => "GraphQL",
        "groovy" => "Groovy",
        "hcl" => "Terraform",
        "julia" => "Julia",
        "less" => "Less",
        "nix" => "Nix",
        "odin" => "Odin",
        "prisma" => "Prisma",
        "proto" => "Proto",
        "rst" => "reStructuredText",
        "scss" => "SCSS",
        "solidity" => "Solidity",
        "starlark" => "Starlark",
        "svelte" => "Svelte",
        "typst" => "Typst",
        "vue" => "Vue.js",
        "wgsl" => "WGSL",
        _ => "",
    }
}

/// Prettier formats this file (by its extension, as Prettier itself
/// decides).
pub fn prettier_formats(file: &str) -> bool {
    let ext = Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "js" | "jsx"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "css"
            | "scss"
            | "less"
            | "html"
            | "htm"
            | "vue"
            | "json"
            | "jsonc"
            | "json5"
            | "md"
            | "markdown"
            | "mdx"
            | "yaml"
            | "yml"
            | "graphql"
            | "gql"
            | "hbs"
            | "handlebars"
    )
}

/// A file name for a document never saved, so that Prettier and the
/// other formatters know its language.
fn untitled_name(grammar: &str) -> &'static str {
    match grammar {
        "javascript" => "untitled.js",
        "typescript" => "untitled.ts",
        "tsx" => "untitled.tsx",
        "css" => "untitled.css",
        "html" => "untitled.html",
        "json" => "untitled.json",
        "jsonc" => "untitled.jsonc",
        "markdown" => "untitled.md",
        "yaml" => "untitled.yaml",
        "rust" => "untitled.rs",
        "python" => "untitled.py",
        "go" => "untitled.go",
        "c" => "untitled.c",
        "cpp" => "untitled.cpp",
        "bash" => "untitled.sh",
        "lua" => "untitled.lua",
        "toml" => "untitled.toml",
        "xml" => "untitled.xml",
        "java" => "untitled.java",
        "zig" => "untitled.zig",
        "scss" => "untitled.scss",
        "less" => "untitled.less",
        "vue" => "untitled.vue",
        "graphql" => "untitled.graphql",
        "kotlin" => "untitled.kt",
        "dart" => "untitled.dart",
        _ => "untitled.txt",
    }
}

/// The formatter programs tried for a language when nothing else
/// formats it: program and arguments (`{buffer_path}` is the file).
pub fn fallback_formatters(grammar: &str) -> &'static [(&'static str, &'static [&'static str])] {
    match grammar {
        "rust" => &[(
            "rustfmt",
            &["--edition", "2021", "--emit", "stdout", "--quiet"],
        )],
        "go" => &[("gofmt", &[])],
        "python" => &[
            (
                "ruff",
                &["format", "--stdin-filename", "{buffer_path}", "-"],
            ),
            (
                "black",
                &["--quiet", "--stdin-filename", "{buffer_path}", "-"],
            ),
        ],
        "c" | "cpp" => &[("clang-format", &["--assume-filename={buffer_path}"])],
        "bash" => &[("shfmt", &["-filename", "{buffer_path}"])],
        "lua" => &[("stylua", &["--stdin-filepath", "{buffer_path}", "-"])],
        "toml" => &[("taplo", &["fmt", "-"])],
        "zig" => &[("zig", &["fmt", "--stdin"])],
        "xml" => &[("xmllint", &["--format", "-"])],
        "java" => &[("google-java-format", &["-"])],
        "elixir" => &[("mix", &["format", "-"])],
        "dart" => &[("dart", &["format", "--output=show"])],
        "swift" => &[("swift-format", &["format"])],
        "kotlin" => &[("ktfmt", &["-"])],
        "haskell" => &[("ormolu", &["--stdin-input-file", "{buffer_path}"])],
        "sql" => &[("sql-formatter", &[])],
        _ => &[],
    }
}

// ---- running ------------------------------------------------------------------

/// One step that runs as a program: its command line and folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Shown when it fails.
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// `PATH` with NotepadEX's own Node.js first (Prettier without node
    /// on the machine).
    pub path_env: Option<std::ffi::OsString>,
    /// The variables of the project's toolchains (crate::toolchains).
    pub env: Vec<(String, String)>,
}

/// What formats a document: programs first, then (maybe) its language
/// server.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub steps: Vec<StepKind>,
    pub then_server: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    Run(Step),
    /// Prettier, installed first when it is not found.
    Prettier {
        args: Vec<String>,
        root: PathBuf,
    },
}

impl StepKind {
    fn name(&self) -> &str {
        match self {
            StepKind::Run(step) => &step.name,
            StepKind::Prettier { .. } => "Prettier",
        }
    }
}

pub fn substitute(arg: &str, path: &str) -> String {
    arg.replace("{buffer_path}", path)
}

/// Prettier's command-line options from Zed's `"prettier"` settings
/// (`tabWidth: 4` → `--tab-width=4`, `plugins` → `--plugin`), the
/// editor's indentation unless a config file says otherwise, and the
/// range of a selection.
pub fn prettier_args(
    file: &str,
    options: &BTreeMap<String, Value>,
    indent: (usize, bool),
    range: Option<(usize, usize)>,
) -> Vec<String> {
    let mut a = vec![
        "--stdin-filepath".to_string(),
        file.to_string(),
        "--config-precedence".into(),
        "prefer-file".into(),
        "--end-of-line".into(),
        "auto".into(),
    ];
    let has = |k: &str| options.contains_key(k);
    if !has("tabWidth") {
        a.push(format!("--tab-width={}", indent.0));
    }
    if !has("useTabs") && !indent.1 {
        a.push("--use-tabs".into());
    }
    for (k, v) in options {
        let flag: String = k
            .chars()
            .flat_map(|c| {
                if c.is_ascii_uppercase() {
                    vec!['-', c.to_ascii_lowercase()]
                } else {
                    vec![c]
                }
            })
            .collect();
        match (k.as_str(), v) {
            ("plugins", Value::Array(list)) => {
                for p in list.iter().filter_map(Value::as_str) {
                    a.push(format!("--plugin={p}"));
                }
            }
            (_, Value::Bool(true)) => a.push(format!("--{flag}")),
            (_, Value::Bool(false)) => a.push(format!("--no-{flag}")),
            (_, Value::Number(n)) => a.push(format!("--{flag}={n}")),
            (_, Value::String(s)) => a.push(format!("--{flag}={s}")),
            _ => {}
        }
    }
    if let Some((start, end)) = range {
        a.push(format!("--range-start={start}"));
        a.push(format!("--range-end={end}"));
    }
    a
}

/// The output of a formatter, with the line breaks of the input when it
/// changed them all (most write `\n`).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn keep_line_breaks(input: &str, output: String) -> String {
    if input.contains("\r\n") && !output.contains("\r\n") {
        output.replace('\n', "\r\n")
    } else {
        output
    }
}

#[cfg(not(target_arch = "wasm32"))]
use nex_lsp::servers::PRETTIER;
#[cfg(not(target_arch = "wasm32"))]
/// Runs one formatter program on `text`, restricted to `limits` when there
/// are some: its output, or why not.
pub fn run_step(
    step: &Step,
    text: &str,
    limits: Option<&nex_fence::Limits>,
) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut cmd = match limits {
        Some(l) => l.command(&step.program)?,
        None => Command::new(&step.program),
    };
    cmd.args(&step.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(d) = step
        .cwd
        .as_ref()
        .filter(|d| crate::drives::is_dir(d) == Some(true))
    {
        cmd.current_dir(d);
    }
    cmd.envs(step.env.iter().map(|(k, v)| (k, v)));
    if let Some(p) = &step.path_env {
        cmd.env("PATH", p);
    }
    nex_lsp::install::hide_console(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{} could not start: {e}", step.name))?;
    let mut stdin = child.stdin.take().expect("stdin");
    let input = text.as_bytes().to_vec();
    // written from a thread of its own, so that a full stdout pipe does
    // not block both sides
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("it failed")
            .to_string();
        return Err(format!("{}: {first}", step.name));
    }
    let formatted =
        String::from_utf8(out.stdout).map_err(|_| crate::said!("{}: not UTF-8", step.name))?;
    if formatted.is_empty() && !text.trim().is_empty() {
        return Err(format!("{} gave nothing back", step.name));
    }
    Ok(keep_line_breaks(text, formatted))
}

#[cfg(not(target_arch = "wasm32"))]
/// Prettier of the project (`node_modules/.bin`, from the file's folder
/// up), on `PATH`, or the one NotepadEX installed.
fn find_prettier(from: Option<&Path>) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "prettier.cmd"
    } else {
        "prettier"
    };
    let nearest = |from: &Path| {
        let from = from.to_path_buf();
        move || {
            from.ancestors()
                .map(|d| d.join("node_modules").join(".bin").join(name))
                .find(|p| p.is_file())
        }
    };
    if let Some(p) = from.and_then(|d| crate::drives::ask(d, nearest(d)).flatten()) {
        return Some(p);
    }
    nex_lsp::install::which("prettier", install_dir().as_deref(), PRETTIER.id)
}

#[cfg(not(target_arch = "wasm32"))]
fn install_dir() -> Option<PathBuf> {
    crate::lsp::config_dir().map(|d| d.join("lsp-servers"))
}

/// A program on the `PATH` of `env`, or where package managers put them.
#[cfg(not(target_arch = "wasm32"))]
fn which(name: &str, env: &[(String, String)]) -> Option<PathBuf> {
    crate::toolchains::which(name, env)
}

#[cfg(target_arch = "wasm32")]
fn which(_: &str, _: &[(String, String)]) -> Option<PathBuf> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
/// `PATH` with NotepadEX's own Node.js first, when it has one.
fn node_path() -> Option<std::ffi::OsString> {
    let dir = nex_lsp::install::private_node_dir(&install_dir()?)?;
    Some(nex_lsp::install::path_with(&dir))
}

/// Runs a plan's program steps one after the other.
#[cfg(target_arch = "wasm32")]
fn run_plan(_: Vec<StepKind>, _: String, _: Option<nex_fence::Limits>) -> Result<String, String> {
    Err("Formatters do not run in the web app".into())
}

/// Runs a plan's program steps one after the other.
#[cfg(not(target_arch = "wasm32"))]
fn run_plan(
    steps: Vec<StepKind>,
    text: String,
    limits: Option<nex_fence::Limits>,
) -> Result<String, String> {
    let mut text = text;
    for s in steps {
        let step = match s {
            StepKind::Run(step) => step,
            StepKind::Prettier { args, root } => {
                let program = match find_prettier(Some(&root)) {
                    Some(p) => p,
                    None => {
                        let dir = install_dir().ok_or("no settings folder to install Prettier")?;
                        nex_lsp::install::install(&PRETTIER, &dir)
                            .map_err(|e| format!("Prettier could not be installed: {e}"))?;
                        find_prettier(None).ok_or("Prettier was installed but is not found")?
                    }
                };
                Step {
                    name: "Prettier".into(),
                    program,
                    args,
                    cwd: Some(root),
                    path_env: node_path(),
                    env: Vec::new(),
                }
            }
        };
        text = run_step(&step, &text, limits.as_ref()).map_err(|e| {
            e + limits
                .as_ref()
                .map_or("", |_| crate::restricted::HINT_AFTER)
        })?;
    }
    Ok(text)
}

/// Replaces the text of `doc` with `new` as one undo step, changing only
/// what differs (lines the formatter left alone keep their marks), and
/// keeps the caret in its place in the text around it.
pub fn apply(doc: &mut nex_core::Document, new: &str) -> bool {
    let old = doc.text();
    if old == new {
        return false;
    }
    let ops = similar::capture_diff_slices(
        similar::Algorithm::Myers,
        &old.chars().collect::<Vec<_>>(),
        &new.chars().collect::<Vec<_>>(),
    );
    let new_chars: Vec<char> = new.chars().collect();
    // from the end, so that earlier positions stay valid
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for op in ops {
        let (tag, a, b) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            continue;
        }
        edits.push((
            a.start,
            a.end,
            new_chars[b.start..b.end].iter().collect::<String>(),
        ));
    }
    let caret = doc.sel.caret;
    let mut shift: isize = 0;
    doc.begin_undo_group();
    for (a, b, text) in edits.iter().rev() {
        if *b <= caret {
            shift += text.chars().count() as isize - (*b - *a) as isize;
        }
        doc.replace_range(*a, *b, text);
    }
    doc.end_undo_group();
    let to = (caret as isize + shift).clamp(0, doc.len_chars() as isize) as usize;
    doc.set_caret(to, false);
    true
}

// ---- the editor's side --------------------------------------------------------

struct Job {
    tab: u64,
    revision: u64,
    then_save: bool,
    then_server: bool,
    deadline: f64,
    rx: Receiver<Result<String, String>>,
}

#[derive(Default)]
pub struct Formatters {
    /// Edit > Format on Save (config.xml), for languages whose
    /// settings.json says nothing.
    pub on_save: bool,
    jobs: Vec<Job>,
    /// The user was asked whether to install Prettier, and agreed.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    prettier_asked: bool,
    prettier_allowed: bool,
}

fn grammar(app: &App, index: usize) -> Option<&'static str> {
    let lang = crate::lsp::language_of(app, index);
    let file = app.tabs[index]
        .doc
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    nex_syntax::grammars::for_npp_language(lang, file).map(|g| g.name)
}

/// The settings and the formatters for tab `index` (a document index).
fn plan(app: &mut App, ctx: &egui::Context, index: usize, range: bool) -> Result<Plan, String> {
    let path = app.tabs[index].doc.path.clone();
    let root = crate::tasks::project_root(app, path.as_deref());
    let g = grammar(app, index).unwrap_or("");
    let npp_name = crate::lsp::language_of(app, index).name.to_string();
    let (files, errors) = read_settings(root.as_deref());
    if let Some(e) = errors.first() {
        return Err(e.clone());
    }
    let e = effective(&files, &[zed_language(g), npp_name.as_str()]);
    let file = path
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| untitled_name(g).to_string());
    let cwd = root.clone().or_else(|| {
        path.as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    });
    // a document without a file is in no project, whatever folder NotepadEX
    // was started in
    let cwd = cwd.unwrap_or_else(crate::app::config_dir);
    let indent = {
        let saved = app.active;
        app.active = index;
        let i = crate::lang_prefs::active_indent(app);
        app.active = saved;
        (i.size, i.spaces)
    };
    let selection = range.then(|| {
        let d = &app.tabs[index].doc;
        let text = d.text();
        // Prettier counts in UTF-16 units, as JavaScript does
        let utf16 = |c: usize| -> usize { text.chars().take(c).map(char::len_utf16).sum() };
        (utf16(d.sel.start()), utf16(d.sel.end()))
    });
    // Prettier needs Node.js, which a browser does not have
    let prettier_ok =
        !crate::platform::IS_WEB && e.prettier_allowed.unwrap_or(true) && prettier_formats(&file);
    let prettier = |sel| StepKind::Prettier {
        args: prettier_args(&file, &e.prettier, indent, sel),
        root: cwd.clone(),
    };
    let server = crate::lsp_features::can_format(app, ctx, index);
    #[cfg(not(target_arch = "wasm32"))]
    let env = crate::toolchains::activated_for(app, path.as_deref());
    #[cfg(target_arch = "wasm32")]
    let env = Vec::new();
    let mut p = Plan::default();
    for f in &e.formatter {
        match f {
            Formatter::Auto => {
                if prettier_ok {
                    p.steps.push(prettier(selection));
                } else if server {
                    p.then_server = true;
                } else if let Some((program, args)) = fallback_formatters(g)
                    .iter()
                    .find_map(|(n, a)| which(n, &env).map(|p| (p, *a)))
                {
                    if range {
                        return Err("This formatter cannot format a selection".into());
                    }
                    p.steps.push(StepKind::Run(Step {
                        name: program
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        program: program.clone(),
                        args: args.iter().map(|a| substitute(a, &file)).collect(),
                        cwd: path
                            .as_deref()
                            .and_then(Path::parent)
                            .map(Path::to_path_buf)
                            .or_else(|| Some(cwd.clone())),
                        path_env: None,
                        env: env.clone(),
                    }));
                }
            }
            Formatter::LanguageServer => p.then_server = true,
            Formatter::Prettier => p.steps.push(prettier(selection)),
            Formatter::External { command, arguments } => {
                if range {
                    return Err(format!("{command} cannot format a selection"));
                }
                let program = which(command, &env).unwrap_or_else(|| PathBuf::from(command));
                p.steps.push(StepKind::Run(Step {
                    name: command.clone(),
                    program,
                    args: arguments.iter().map(|a| substitute(a, &file)).collect(),
                    cwd: Some(cwd.clone()),
                    path_env: None,
                    env: env.clone(),
                }));
            }
        }
    }
    Ok(p)
}

/// Format on save for tab `index`: settings.json, else the Edit menu's
/// toggle or `lsp.json`'s.
fn format_on_save(app: &mut App, ctx: &egui::Context, index: usize) -> bool {
    let path = app.tabs[index].doc.path.clone();
    let root = crate::tasks::project_root(app, path.as_deref());
    let g = grammar(app, index).unwrap_or("");
    let npp_name = crate::lsp::language_of(app, index).name.to_string();
    let (files, _) = read_settings(root.as_deref());
    let e = effective(&files, &[zed_language(g), npp_name.as_str()]);
    let server = crate::lsp_features::server_format_on_save(app, ctx);
    e.format_on_save.unwrap_or(app.formatters.on_save || server)
}

/// A document to format once Prettier may be installed.
pub struct Waiting {
    tab: u64,
    then_save: bool,
    range: bool,
}

/// Whether `steps` have to wait for the user to let Prettier be installed;
/// asks then.
#[cfg(not(target_arch = "wasm32"))]
fn ask_for_prettier(app: &mut App, ctx: &egui::Context, steps: &[StepKind], w: Waiting) -> bool {
    use nex_lsp::config::MayInstall;
    let missing = steps.iter().any(
        |s| matches!(s, StepKind::Prettier { root, .. } if find_prettier(Some(root)).is_none()),
    );
    if !missing || app.formatters.prettier_allowed {
        return false;
    }
    match crate::lsp::install_config(app, ctx).may_install(PRETTIER.id) {
        MayInstall::Yes => return false,
        // a save goes ahead without it; asked for by hand, it is offered
        MayInstall::No if w.then_save => return true,
        _ if w.then_save && app.formatters.prettier_asked => return true,
        _ => {}
    }
    app.formatters.prettier_asked = true;
    let offer = nex_lsp::install::offer(&PRETTIER, install_dir().as_deref());
    // asked for by hand: the user waits for it
    let open = !w.then_save;
    let of = crate::lsp_features::Offered::Prettier(w);
    crate::lsp_features::ask_install(app, ctx, of, &offer, open);
    true
}

#[cfg(target_arch = "wasm32")]
fn ask_for_prettier(_: &mut App, _: &egui::Context, _: &[StepKind], _: Waiting) -> bool {
    false
}

/// What the user said to installing Prettier: the document that waited is
/// formatted (and saved again, if it was a save).
pub fn prettier_answer(
    app: &mut App,
    ctx: &egui::Context,
    waiting: Waiting,
    answer: nex_lsp::Consent,
) {
    use nex_lsp::Consent;
    let config = crate::lsp::install_config(app, ctx);
    match answer {
        Consent::NotNow => return,
        Consent::Never => return config.set_declined("prettier", true),
        Consent::Install => config.set_declined("prettier", false),
    }
    app.formatters.prettier_allowed = true;
    let Some(index) = tab_index(app, waiting.tab) else {
        return;
    };
    app.notify(ctx, "Installing Prettier");
    if let Err(e) = start(app, ctx, index, waiting.then_save, waiting.range) {
        app.notify(ctx, crate::said!("Not formatted: {e}"));
    }
}

/// Formats tab `index` (and saves it after, with `then_save`). False when
/// nothing formats it.
fn start(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    then_save: bool,
    range: bool,
) -> Result<bool, String> {
    let p = plan(app, ctx, index, range)?;
    if p.steps.is_empty() {
        if p.then_server {
            if range {
                let saved = app.active;
                app.active = index;
                crate::lsp_features::command(app, ctx, crate::lsp::CMD_LSP_FORMAT_SELECTION);
                app.active = saved;
                return Ok(true);
            } else {
                return Ok(crate::lsp_features::format_with_server(
                    app, ctx, index, then_save,
                ));
            }
        }
        return Ok(false);
    }
    // the project says which programs run, and they read its settings and
    // plugins
    let path = app.tabs[index].doc.path.clone();
    if let Some(dir) = path.as_deref().and_then(Path::parent) {
        if !crate::trust::is_trusted(dir) {
            let names: Vec<&str> = p.steps.iter().map(StepKind::name).collect();
            let what = crate::said!("the formatter {}", names.join(" and "));
            if then_save {
                crate::trust::held(dir, &what);
                return Ok(false);
            }
            crate::trust::ask(dir, &what);
            return Err("the folder is not trusted".into());
        }
    }
    let waiting = Waiting {
        tab: app.tabs[index].id,
        then_save,
        range,
    };
    if ask_for_prettier(app, ctx, &p.steps, waiting) {
        // a save does not wait for the answer
        return Ok(!then_save);
    }
    let (tx, rx) = channel();
    let text = app.tabs[index].doc.text();
    let steps = p.steps;
    #[cfg(target_arch = "wasm32")]
    let limits = None;
    #[cfg(not(target_arch = "wasm32"))]
    let limits = match path.as_deref().and_then(Path::parent) {
        Some(dir) => {
            let tools = crate::toolchains::activated(app, dir);
            crate::restricted::limits(app, &[dir], &tools)?
        }
        None => None,
    };
    let repaint = ctx.clone();
    crate::platform::on_thread(move || {
        let _ = tx.send(run_plan(steps, text, limits));
        repaint.request_repaint();
    });
    let deadline = ctx.input(|i| i.time) + SAVE_TIMEOUT;
    app.formatters.jobs.push(Job {
        tab: app.tabs[index].id,
        revision: app.tabs[index].doc.revision(),
        then_save,
        then_server: p.then_server,
        deadline,
        rx,
    });
    Ok(true)
}

/// File > Save: formats first when format on save is on. True when the
/// save waits for the formatting.
pub fn format_before_save(app: &mut App, ctx: &egui::Context, index: usize) -> bool {
    if !format_on_save(app, ctx, index) {
        return false;
    }
    match start(app, ctx, index, true, false) {
        Ok(started) => started,
        Err(e) => {
            app.notify(ctx, crate::said!("Not formatted: {e}"));
            false
        }
    }
}

fn tab_index(app: &App, tab: u64) -> Option<usize> {
    app.tabs.iter().position(|t| t.id == tab)
}

/// Once a frame: the formatting that finished, and saves that waited too
/// long.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.formatters.jobs.is_empty() {
        return;
    }
    let now = ctx.input(|i| i.time);
    let mut done = Vec::new();
    app.formatters.jobs.retain_mut(|j| match j.rx.try_recv() {
        Ok(r) => {
            done.push((j.tab, j.revision, j.then_save, j.then_server, Some(r)));
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) if j.then_save && now >= j.deadline => {
            // the save goes ahead; the late result is dropped
            done.push((j.tab, j.revision, true, false, None));
            false
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => true,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
    });
    for (tab, revision, then_save, then_server, result) in done {
        let Some(i) = tab_index(app, tab) else {
            continue;
        };
        match result {
            Some(Ok(text)) => {
                if app.tabs[i].doc.revision() != revision {
                    app.notify(ctx, "Not formatted: the document changed meanwhile");
                } else {
                    apply(&mut app.tabs[i].doc, &text);
                    app.tabs[i].view.reveal_caret = true;
                }
            }
            Some(Err(e)) => app.notify(ctx, crate::said!("Not formatted: {e}")),
            None => app.notify(ctx, "Saved without formatting: the formatter took too long"),
        }
        if then_server && crate::lsp_features::format_with_server(app, ctx, i, then_save) {
            continue;
        }
        if then_save {
            app.save_in_background(i, false);
        }
    }
}

/// Opens (or makes) a settings.json with the formatter settings shown.
fn edit(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    let example = "// Zed's settings: NotepadEX reads the formatting ones.\n\
{\n  // \"auto\" (Prettier, else the language server, else a formatter program),\n  // \"language_server\", \"prettier\", or a command that reads the text and\n  // writes it formatted:\n  // \"formatter\": { \"external\": { \"command\": \"rustfmt\", \"arguments\": [\"--edition\", \"2021\"] } },\n  \"formatter\": \"auto\",\n  // \"format_on_save\": \"on\",\n  \"prettier\": {\n    // \"allowed\": true,\n    // \"singleQuote\": true,\n    // \"plugins\": [\"prettier-plugin-tailwindcss\"]\n  },\n  \"languages\": {\n    // \"Python\": { \"formatter\": { \"external\": { \"command\": \"black\", \"arguments\": [\"-q\", \"-\"] } } }\n  }\n}\n";
    if crate::sftp::open_or_make(app, &path, example) {
        return;
    }
    if crate::drives::refuses(app, &path) {
        return;
    }
    if !path.exists() {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = nex_core::safe_write::write(&path, example) {
            app.notify(ctx, format!("{}: {e}", path.display()));
            return;
        }
    }
    app.open_path(&path);
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_FORMAT_ON_SAVE && app.formatters.on_save
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if crate::platform::IS_WEB && matches!(id, CMD_EDIT_PROJECT_SETTINGS | CMD_EDIT_GLOBAL_SETTINGS)
    {
        app.notify(ctx, "Formatter programs do not run in the web app");
        return;
    }
    if id == CMD_LIST_SETTINGS {
        crate::settings_json::list::open(app, ctx);
        return;
    }
    if app.tabs.is_empty() {
        return;
    }
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    match id {
        CMD_FORMAT | CMD_FORMAT_SELECTION => {
            let range = id == CMD_FORMAT_SELECTION;
            if range && app.tabs[index].doc.sel.is_empty() {
                app.notify(ctx, "Select the text to format first");
                return;
            }
            match start(app, ctx, index, false, range) {
                Ok(true) => {}
                Ok(false) => {
                    let g = grammar(app, index).unwrap_or("");
                    let hint = match fallback_formatters(g).first() {
                        // the web app cannot have more formatters
                        _ if crate::platform::IS_WEB => String::new(),
                        Some((program, _)) => {
                            format!(" (install {program}, or set one in settings.json)")
                        }
                        None => " (set one in settings.json)".into(),
                    };
                    app.notify(ctx, format!("No formatter for this language{hint}"));
                }
                Err(e) => app.notify(ctx, crate::said!("Not formatted: {e}")),
            }
        }
        CMD_FORMAT_ON_SAVE => {
            // on by lsp.json counts as on
            let server = crate::lsp_features::server_format_on_save(app, ctx);
            let on = !(app.formatters.on_save || server);
            app.formatters.on_save = on;
            if !on {
                crate::lsp_features::stop_format_on_save(app, ctx);
            }
            app.notify(
                ctx,
                format!("Format on save {}", if on { "on" } else { "off" }),
            );
        }
        CMD_EDIT_PROJECT_SETTINGS => {
            let path = app.tabs[index].doc.path.clone();
            match crate::tasks::project_root(app, path.as_deref())
                .or_else(|| app.panels.folders.first().cloned())
            {
                Some(r) => edit(app, ctx, r.join(".zed").join("settings.json")),
                None => app.notify(
                    ctx,
                    "Save the document, or open a folder as workspace, to have project settings",
                ),
            }
        }
        CMD_EDIT_GLOBAL_SETTINGS => edit(app, ctx, global_settings_file()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatter_settings() {
        let s = parse_settings(
            r#"// comment
            {
              "formatter": "prettier",
              "format_on_save": "off",
              "prettier": { "allowed": true, "singleQuote": true, "plugins": ["p1"] },
              "languages": {
                "Rust": {
                  "formatter": { "external": { "command": "rustfmt", "arguments": ["--edition", "2021"] } },
                  "format_on_save": "on",
                },
                "Python": { "formatter": ["language_server", { "external": { "command": "black", "arguments": ["-"] } }] },
              },
            }"#,
        )
        .unwrap();
        assert_eq!(s.top.formatter, Some(vec![Formatter::Prettier]));
        assert_eq!(s.top.format_on_save, Some(false));
        assert_eq!(s.top.prettier_allowed, Some(true));
        let rust = effective(std::slice::from_ref(&s), &["Rust"]);
        assert_eq!(
            rust.formatter,
            vec![Formatter::External {
                command: "rustfmt".into(),
                arguments: vec!["--edition".into(), "2021".into()]
            }]
        );
        assert_eq!(rust.format_on_save, Some(true));
        let py = effective(std::slice::from_ref(&s), &["python"]);
        assert_eq!(py.formatter.len(), 2);
        assert_eq!(py.formatter[0], Formatter::LanguageServer);
        let js = effective(std::slice::from_ref(&s), &["JavaScript"]);
        assert_eq!(js.formatter, vec![Formatter::Prettier]);
        assert_eq!(js.prettier.get("singleQuote"), Some(&Value::Bool(true)));
        // nothing set: auto
        assert_eq!(effective(&[], &["Go"]).formatter, vec![Formatter::Auto]);
        // the project's file wins over the global one
        let project = parse_settings(r#"{ "formatter": "language_server" }"#).unwrap();
        let both = effective(&[s.clone(), project], &["JavaScript"]);
        assert_eq!(both.formatter, vec![Formatter::LanguageServer]);
        assert!(parse_settings(r#"{ "formatter": "nonsense" }"#).is_err());
        assert_eq!(parse_settings("").unwrap(), Settings::default());
    }

    #[test]
    fn prettier_command_line() {
        let mut o = BTreeMap::new();
        o.insert("singleQuote".to_string(), Value::Bool(true));
        o.insert("printWidth".to_string(), serde_json::json!(100));
        o.insert("semi".to_string(), Value::Bool(false));
        o.insert("plugins".to_string(), serde_json::json!(["a", "b"]));
        let a = prettier_args("/p/x.ts", &o, (2, true), Some((3, 9)));
        assert_eq!(&a[..2], &["--stdin-filepath", "/p/x.ts"]);
        assert!(a.contains(&"--config-precedence".to_string()));
        assert!(a.contains(&"--tab-width=2".to_string()));
        assert!(!a.contains(&"--use-tabs".to_string()));
        assert!(a.contains(&"--single-quote".to_string()));
        assert!(a.contains(&"--print-width=100".to_string()));
        assert!(a.contains(&"--no-semi".to_string()));
        assert!(a.contains(&"--plugin=a".to_string()) && a.contains(&"--plugin=b".to_string()));
        assert!(a.contains(&"--range-start=3".to_string()));
        assert!(a.contains(&"--range-end=9".to_string()));
        // tabs from the editor; the settings' tab width wins
        let mut o = BTreeMap::new();
        o.insert("tabWidth".to_string(), serde_json::json!(8));
        let a = prettier_args("x.css", &o, (4, false), None);
        assert!(a.contains(&"--use-tabs".to_string()));
        assert!(a.contains(&"--tab-width=8".to_string()));
        assert!(!a.contains(&"--tab-width=4".to_string()));
    }

    #[test]
    fn languages_and_files() {
        assert!(prettier_formats("/a/b.tsx"));
        assert!(prettier_formats("README.MD"));
        assert!(prettier_formats("x.yml"));
        assert!(!prettier_formats("main.rs"));
        assert!(!prettier_formats("Makefile"));
        assert_eq!(zed_language("cpp"), "C++");
        assert_eq!(zed_language("bash"), "Shell Script");
        assert_eq!(
            substitute("--assume-filename={buffer_path}", "/a b/c.c"),
            "--assume-filename=/a b/c.c"
        );
        assert!(!fallback_formatters("rust").is_empty());
        assert!(fallback_formatters("nothing").is_empty());
    }

    #[test]
    fn line_breaks_are_kept() {
        assert_eq!(
            keep_line_breaks("a\r\nb\r\n", "a\nb\n".into()),
            "a\r\nb\r\n"
        );
        assert_eq!(keep_line_breaks("a\nb\n", "a\nb\n".into()), "a\nb\n");
    }

    #[cfg(unix)]
    #[test]
    fn external_programs_run() {
        let step = Step {
            name: "tr".into(),
            program: "tr".into(),
            args: vec!["a-z".into(), "A-Z".into()],
            cwd: None,
            path_env: None,
            env: Vec::new(),
        };
        assert_eq!(
            run_step(&step, "fn main() {}\n", None).unwrap(),
            "FN MAIN() {}\n"
        );
        let failing = Step {
            name: "false".into(),
            program: "false".into(),
            args: vec![],
            cwd: None,
            path_env: None,
            env: Vec::new(),
        };
        assert!(run_step(&failing, "x", None).is_err());
        let missing = Step {
            name: "nope".into(),
            program: "/no/such/formatter".into(),
            args: vec![],
            cwd: None,
            path_env: None,
            env: Vec::new(),
        };
        assert!(run_step(&missing, "x", None)
            .unwrap_err()
            .contains("could not start"));
    }

    #[test]
    fn applying_keeps_the_caret_and_undoes_at_once() {
        let mut doc = nex_core::Document::default();
        doc.insert("fn  main( ){\nlet x=1;\n}\n");
        doc.set_caret(doc.text().find("x=").unwrap(), false);
        let changed = apply(&mut doc, "fn main() {\n    let x = 1;\n}\n");
        assert!(changed);
        assert_eq!(doc.text(), "fn main() {\n    let x = 1;\n}\n");
        // still before the x
        assert_eq!(doc.slice(doc.sel.caret, doc.sel.caret + 1), "x");
        doc.undo();
        assert_eq!(doc.text(), "fn  main( ){\nlet x=1;\n}\n");
        assert!(!apply(&mut doc, "fn  main( ){\nlet x=1;\n}\n"));
    }
}
