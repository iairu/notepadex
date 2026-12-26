//! Beyond Notepad++: tasks, as in Zed. A task is a command with a label,
//! run in a terminal of its own (View > Terminal shows it beside the
//! shell, marked ▶ running, ✓ done or ✗ failed).
//!
//! * Tasks come from `tasks.json` files in Zed's format: `.zed/tasks.json`
//!   in the Folder as Workspace roots and the active document's
//!   repository, `tasks.json` in NotepadEX's settings folder for every
//!   project, and `.vscode/tasks.json` (converted as Zed does).
//! * Each language brings its own (Rust: Check, Run, Test; Python: run
//!   the file; Go, JavaScript, Bash, C...).
//! * Runnables: zedex's `runnables.scm` queries find tests, `main`
//!   functions and `package.json` scripts; a ▶ in the margin runs the
//!   task for them, and Run > Run Runnable at Caret too. A task of
//!   `tasks.json` with `"tags": ["rust-test"]` is offered there as well.
//! * Extensions bring tasks too: `languages/<name>/tasks.json` of an
//!   enabled zedex extension, for documents in that language (as Zed's
//!   extensions do).
//! * Run > Run Task… (or `!` in the command palette) is Zed's task modal:
//!   the tasks run lately first (↻), then the others. What is typed runs
//!   as a one-off command (Alt+Enter, or Enter when no task matches),
//!   kept with the recent tasks; Ctrl+Enter runs without keeping it; Tab
//!   puts the selected task's command in the input to change it;
//!   Shift+Delete forgets a recent one. Run > Rerun Last Task runs the
//!   last one again.
//! * The errors a task writes are underlined in their files and listed by
//!   Show Problems (crate::build_errors). `"problem_matcher"`, VS Code's
//!   `problemMatcher`, describes a form not known there, or `[]` turns it
//!   off for the task.
//! * `"depends_on"` names tasks that run first ([`runs`]), one after the
//!   other, or all at once with `"depends_order": "parallel"`; in
//!   `.vscode/tasks.json` they are `dependsOn` and `dependsOrder`, all at
//!   once unless it says `"sequence"`, as in VS Code.
//! * The web app runs tasks too, as JavaScript in a worker of the
//!   browser (the `web` module): a one-off command is JavaScript, and a task
//!   running `node` (or `deno`, `bun`) on an open file runs that file's
//!   text. Its output goes to a tab of its own. Open `tasks.json` files
//!   (tabs of that name) hold its tasks.
//!
//! Commands and arguments can use Zed's variables (`$ZED_FILE`,
//! `${ZED_ROW}`, `${ZED_SELECTED_TEXT:default}`, see [`Context`]); a task
//! whose variables have no value here is not offered.

mod runs;

use crate::app::App;
use serde_json::Value;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CMD_TASK_SPAWN: i32 = 900_900;
pub const CMD_TASK_RERUN: i32 = 900_901;
pub const CMD_TASK_RUNNABLE: i32 = 900_902;
pub const CMD_TASK_EDIT: i32 = 900_903;
pub const CMD_TASK_EDIT_GLOBAL: i32 = 900_904;
pub const CMD_TASK_STOP: i32 = 900_905;
pub const CMD_TASK_CLEAR_ERRORS: i32 = 900_906;

pub fn handles(id: i32) -> bool {
    (CMD_TASK_SPAWN..=CMD_TASK_CLEAR_ERRORS).contains(&id)
}

/// Run menu: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Run Task…", CMD_TASK_SPAWN),
    ("Rerun Last Task", CMD_TASK_RERUN),
    ("Run Runnable at Caret", CMD_TASK_RUNNABLE),
    ("Stop Task", CMD_TASK_STOP),
    ("Clear Build Errors", CMD_TASK_CLEAR_ERRORS),
    ("", 0),
    ("Edit Project Tasks (tasks.json)", CMD_TASK_EDIT),
    ("Edit Global Tasks (tasks.json)", CMD_TASK_EDIT_GLOBAL),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Tasks: {}", t.trim_end_matches('…')), *id))
}

/// When a task's terminal comes to the front (Zed's `reveal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reveal {
    #[default]
    Always,
    NoFocus,
    Never,
}

/// When a task's terminal closes by itself (Zed's `hide`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hide {
    #[default]
    Never,
    Always,
    OnSuccess,
}

/// A task as written: its texts may hold variables.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaskDef {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<String>,
    pub use_new_terminal: bool,
    pub allow_concurrent_runs: bool,
    pub reveal: Reveal,
    pub hide: Hide,
    /// Run through this shell program instead of the system's.
    pub shell: Option<Vec<String>>,
    /// The labels of the tasks that run first, and whether one after the
    /// other rather than all at once.
    pub depends_on: Vec<String>,
    pub in_sequence: bool,
    /// It goes on running (a server, a watcher): what depends on it does
    /// not wait for its end.
    pub background: bool,
    /// How its errors are written ([`crate::build_errors::Rules`]).
    pub problem_matcher: Value,
    pub tags: Vec<String>,
    /// Where it comes from: a file, an extension, or the language.
    pub source: String,
}

/// A task with its variables filled in, ready to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    /// Whether a key of the environment was filled in.
    pub secret: bool,
    /// The project it was filled in for, which may not be where it runs.
    pub project: Option<PathBuf>,
    pub use_new_terminal: bool,
    pub allow_concurrent_runs: bool,
    pub reveal: Reveal,
    pub hide: Hide,
    pub shell: Option<Vec<String>>,
    /// The labels of the tasks that run first, and whether one after the
    /// other rather than all at once.
    pub depends_on: Vec<String>,
    pub in_sequence: bool,
    /// It goes on running (a server, a watcher): what depends on it does
    /// not wait for its end.
    pub background: bool,
    /// How its errors are written ([`crate::build_errors::Rules`]).
    pub problem_matcher: Value,
    /// The command as typed, for a one-off task (Zed's oneshot).
    pub one_off: Option<String>,
}

// ---- tasks.json -----------------------------------------------------------

/// The first character from `i` on that is not white space or a comment.
fn after_blanks(b: &[char], mut i: usize) -> Option<char> {
    while let Some(&c) = b.get(i) {
        match (c, b.get(i + 1)) {
            ('/', Some('/')) => {
                while b.get(i).is_some_and(|c| *c != '\n') {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            (c, _) if c.is_whitespace() => i += 1,
            _ => return Some(c),
        }
    }
    None
}

/// JSON with `//` and `/* */` comments and trailing commas, as Zed's
/// settings files allow, made plain JSON.
pub fn strip_jsonc(text: &str) -> String {
    let b: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < b.len() {
        let c = b[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                // a trailing comma, also with a comment behind it
                let next = after_blanks(&b, i + 1);
                if !matches!(next, Some('}') | Some(']')) {
                    out.push(c);
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| match a {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        })
        .collect()
}

fn env_of(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect()
}

/// Zed's `shell`: "system", `{"program": "bash"}` or
/// `{"with_arguments": {"program": "bash", "args": ["-c"]}}`.
fn shell_of(v: Option<&Value>) -> Option<Vec<String>> {
    let v = v?;
    if let Some(p) = v.get("program").and_then(Value::as_str) {
        return Some(vec![p.to_string()]);
    }
    let w = v.get("with_arguments")?;
    let mut out = vec![w.get("program")?.as_str()?.to_string()];
    out.extend(strings(w.get("args")));
    Some(out)
}

/// The command of a task; one that runs others needs none.
fn command_of(t: &Value, depends_on: &[String]) -> Option<String> {
    match t.get("command") {
        Some(c) => c.as_str().map(str::to_string),
        None => (!depends_on.is_empty()).then(String::new),
    }
}

/// A list of texts, or a single one.
fn one_or_more(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        v => strings(v),
    }
}

/// The first of `keys` that `t` has: ours, and VS Code's.
fn either<'a>(t: &'a Value, keys: [&str; 2]) -> Option<&'a Value> {
    keys.iter().find_map(|k| t.get(*k))
}

/// Changes the folders in a problem matcher, the only texts of it that
/// can have variables: a pattern is full of `$`.
fn matcher_folders(v: &mut Value, change: &dyn Fn(&str) -> Option<String>) {
    match v {
        Value::Array(list) => list.iter_mut().for_each(|v| matcher_folders(v, change)),
        Value::Object(o) => {
            let place = o.get_mut("fileLocation").and_then(Value::as_array_mut);
            for dir in place.into_iter().flatten() {
                if let Some(new) = dir.as_str().and_then(change) {
                    *dir = Value::String(new);
                }
            }
        }
        _ => {}
    }
}

/// The tasks of a Zed `tasks.json`: an array of task objects.
pub fn parse_tasks_json(text: &str, source: &str) -> Result<Vec<TaskDef>, String> {
    let v: Value = serde_json::from_str(&strip_jsonc(text)).map_err(|e| e.to_string())?;
    let list = v.as_array().ok_or("tasks.json holds a list of tasks")?;
    Ok(list
        .iter()
        .filter_map(|t| {
            let label = t.get("label")?.as_str()?.to_string();
            let depends_on = one_or_more(either(t, ["depends_on", "dependsOn"]));
            let command = command_of(t, &depends_on)?;
            let order = either(t, ["depends_order", "dependsOrder"]).and_then(Value::as_str);
            Some(TaskDef {
                label,
                depends_on,
                in_sequence: order != Some("parallel"),
                background: either(t, ["background", "isBackground"])
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                problem_matcher: either(t, ["problem_matcher", "problemMatcher"])
                    .cloned()
                    .unwrap_or_default(),
                command,
                args: strings(t.get("args")),
                env: env_of(t.get("env")),
                cwd: t.get("cwd").and_then(Value::as_str).map(str::to_string),
                use_new_terminal: t
                    .get("use_new_terminal")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                allow_concurrent_runs: t
                    .get("allow_concurrent_runs")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reveal: match t.get("reveal").and_then(Value::as_str) {
                    Some("no_focus") => Reveal::NoFocus,
                    Some("never") => Reveal::Never,
                    _ => Reveal::Always,
                },
                hide: match t.get("hide").and_then(Value::as_str) {
                    Some("always") => Hide::Always,
                    Some("on_success") => Hide::OnSuccess,
                    _ => Hide::Never,
                },
                shell: shell_of(t.get("shell")),
                tags: strings(t.get("tags")),
                source: source.to_string(),
            })
        })
        .collect())
}

/// VS Code's variables in Zed's terms (as Zed converts `.vscode/tasks.json`).
pub fn from_vscode_vars(s: &str) -> String {
    const MAP: &[(&str, &str)] = &[
        ("${workspaceFolder}", "${ZED_WORKTREE_ROOT}"),
        ("${workspaceRoot}", "${ZED_WORKTREE_ROOT}"),
        ("${file}", "${ZED_FILE}"),
        ("${fileBasename}", "${ZED_FILENAME}"),
        ("${fileBasenameNoExtension}", "${ZED_STEM}"),
        ("${fileDirname}", "${ZED_DIRNAME}"),
        ("${fileExtname}", "${ZED_EXT}"),
        ("${relativeFile}", "${ZED_RELATIVE_FILE}"),
        ("${relativeFileDirname}", "${ZED_RELATIVE_DIR}"),
        ("${lineNumber}", "${ZED_ROW}"),
        ("${selectedText}", "${ZED_SELECTED_TEXT}"),
        ("${cwd}", "${ZED_WORKTREE_ROOT}"),
    ];
    let mut s = s.to_string();
    for (a, b) in MAP {
        s = s.replace(a, b);
    }
    // ${env:NAME}: the environment, as $NAME
    while let Some(i) = s.find("${env:") {
        let Some(end) = s[i..].find('}') else {
            break;
        };
        let name = s[i + 6..i + end].to_string();
        s.replace_range(i..i + end + 1, &format!("${{{name}}}"));
    }
    s
}

/// The tasks of a VS Code `tasks.json` (`{"version": "2.0.0", "tasks":
/// [...]}`): shell and process tasks with a command.
pub fn parse_vscode_tasks(text: &str, source: &str) -> Result<Vec<TaskDef>, String> {
    let v: Value = serde_json::from_str(&strip_jsonc(text)).map_err(|e| e.to_string())?;
    let list = v
        .get("tasks")
        .and_then(Value::as_array)
        .ok_or("no \"tasks\" in tasks.json")?;
    Ok(list
        .iter()
        .filter_map(|t| {
            let depends_on = one_or_more(t.get("dependsOn"));
            let command = command_of(t, &depends_on)?;
            let label = t.get("label").and_then(Value::as_str);
            let label = label.unwrap_or(&command).to_string();
            if label.is_empty() {
                return None;
            }
            let mut problem_matcher = t.get("problemMatcher").cloned().unwrap_or_default();
            matcher_folders(&mut problem_matcher, &|d| Some(from_vscode_vars(d)));
            let opts = t.get("options");
            Some(TaskDef {
                label,
                command: from_vscode_vars(&command),
                depends_on,
                in_sequence: t["dependsOrder"] == "sequence",
                background: t["isBackground"] == true,
                problem_matcher,
                args: strings(t.get("args"))
                    .iter()
                    .map(|a| from_vscode_vars(a))
                    .collect(),
                env: env_of(opts.and_then(|o| o.get("env")))
                    .into_iter()
                    .map(|(k, v)| (k, from_vscode_vars(&v)))
                    .collect(),
                cwd: opts
                    .and_then(|o| o.get("cwd"))
                    .and_then(Value::as_str)
                    .map(from_vscode_vars),
                source: source.to_string(),
                ..Default::default()
            })
        })
        .collect())
}

// ---- variables ------------------------------------------------------------

/// The variables a task can use, by name without the `$`.
pub type Context = BTreeMap<String, String>;

/// Set among the variables of a project whose code runs in Restricted
/// Mode: what its files say is then not filled in with the user's keys.
pub const RESTRICTED: &str = "NOTEPADEX_RESTRICTED";

/// Fills in `$NAME`, `${NAME}` and `${NAME:default}` from `vars`, then
/// from the environment. `None` when a variable has no value and no
/// default (the task is then not offered). `$$` is a `$`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn substitute(s: &str, vars: &Context) -> Option<String> {
    fill(s, vars, &Cell::new(false))
}

/// The same; `secret` is set when a key of the environment was filled in.
/// In Restricted Mode such a variable is empty, as it is not there for the
/// program either.
fn fill(s: &str, vars: &Context, secret: &Cell<bool>) -> Option<String> {
    let lookup = |name: &str, default: bool| -> Option<String> {
        if let Some(v) = vars.get(name) {
            return Some(v.clone());
        }
        let v = std::env::var(name).ok()?;
        if nex_fence::is_secret(name) {
            if vars.contains_key(RESTRICTED) {
                return (!default).then(String::new);
            }
            secret.set(true);
        }
        Some(v)
    };
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if c != '$' {
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        match b.get(i + 1) {
            Some(b'$') => {
                out.push('$');
                i += 2;
            }
            Some(b'{') => {
                // ${NAME} or ${NAME:default}, braces nesting in the default
                let mut depth = 0;
                let mut end = None;
                for (j, ch) in s[i + 2..].char_indices() {
                    match ch {
                        '{' => depth += 1,
                        '}' if depth == 0 => {
                            end = Some(i + 2 + j);
                            break;
                        }
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                let end = end?;
                let inner = &s[i + 2..end];
                let (name, default) = match inner.find(':') {
                    Some(k) => (&inner[..k], Some(&inner[k + 1..])),
                    None => (inner, None),
                };
                match (lookup(name, default.is_some()), default) {
                    (Some(v), _) => out.push_str(&v),
                    (None, Some(d)) => out.push_str(&fill(d, vars, secret)?),
                    (None, None) => return None,
                }
                i = end + 1;
            }
            Some(&n) if n.is_ascii_alphabetic() || n == b'_' => {
                let start = i + 1;
                let mut end = start;
                while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_') {
                    end += 1;
                }
                out.push_str(&lookup(&s[start..end], false)?);
                i = end;
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    Some(out)
}

/// A task filled in from `vars`; `None` when one of its variables has no
/// value. The working folder defaults to the project's root, else the
/// document's folder.
pub fn resolve(def: &TaskDef, vars: &Context) -> Option<Resolved> {
    let project = vars
        .get("ZED_WORKTREE_ROOT")
        .or_else(|| vars.get("ZED_DIRNAME"))
        .map(PathBuf::from);
    let secret = Cell::new(false);
    let cwd = match &def.cwd {
        Some(c) => Some(PathBuf::from(fill(c, vars, &secret)?)),
        None => project.clone(),
    };
    let mut problem_matcher = def.problem_matcher.clone();
    matcher_folders(&mut problem_matcher, &|d| fill(d, vars, &secret));
    let mut task = Resolved {
        label: fill(&def.label, vars, &secret)?,
        command: fill(&def.command, vars, &secret)?,
        args: def
            .args
            .iter()
            .map(|a| fill(a, vars, &secret))
            .collect::<Option<_>>()?,
        env: def
            .env
            .iter()
            .map(|(k, v)| Some((k.clone(), fill(v, vars, &secret)?)))
            .collect::<Option<_>>()?,
        cwd,
        project,
        use_new_terminal: def.use_new_terminal,
        allow_concurrent_runs: def.allow_concurrent_runs,
        reveal: def.reveal,
        hide: def.hide,
        shell: def.shell.clone(),
        depends_on: def
            .depends_on
            .iter()
            .map(|d| fill(d, vars, &secret).unwrap_or_else(|| d.clone()))
            .collect(),
        in_sequence: def.in_sequence,
        background: def.background,
        problem_matcher,
        one_off: None,
        secret: false,
    };
    task.secret = secret.get();
    Some(task)
}

/// A command typed in the task modal, as a task: its label is the
/// command (Zed's oneshot task).
pub fn one_off_def(command: &str) -> TaskDef {
    TaskDef {
        label: command.to_string(),
        command: command.to_string(),
        source: "one-off".into(),
        ..Default::default()
    }
}

/// An argument as a POSIX shell reads it back.
pub fn quote_posix(a: &str) -> String {
    if !a.is_empty()
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%^".contains(c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

/// An argument as PowerShell reads it back.
pub fn quote_powershell(a: &str) -> String {
    if !a.is_empty()
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,+\\".contains(c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "''"))
    }
}

/// The command line of a task: the command as written (it may use the
/// shell's own syntax, as in Zed), then the arguments quoted.
pub fn command_line(r: &Resolved, windows: bool) -> String {
    let mut line = r.command.clone();
    for a in &r.args {
        line.push(' ');
        line.push_str(&if windows {
            quote_powershell(a)
        } else {
            quote_posix(a)
        });
    }
    line
}

/// The words of a task's command. (A command written as a line may have
/// quotes and more: its words are only looked at.)
#[cfg(not(target_arch = "wasm32"))]
pub fn words(r: &Resolved) -> Vec<String> {
    let command = r.command.split_whitespace().map(str::to_string);
    command.chain(r.args.iter().cloned()).collect()
}

/// What runs: the task's shell (or the system's) with the command line.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn argv(r: &Resolved, windows: bool) -> Vec<String> {
    let line = command_line(r, windows);
    match &r.shell {
        Some(sh) if sh.len() > 1 => {
            let mut v = sh.clone();
            v.push(line);
            v
        }
        Some(sh) => {
            let program = sh[0].clone();
            let flag = if program.to_ascii_lowercase().contains("powershell")
                || program.to_ascii_lowercase().contains("pwsh")
            {
                "-Command"
            } else if program.to_ascii_lowercase().ends_with("cmd")
                || program.to_ascii_lowercase().ends_with("cmd.exe")
            {
                "/C"
            } else {
                "-c"
            };
            vec![program, flag.into(), line]
        }
        None if windows => vec![
            "powershell.exe".into(),
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-Command".into(),
            line,
        ],
        None => {
            let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            vec![sh, "-c".into(), line]
        }
    }
}

/// What runs on `server` for a task of a remote folder: its command line in
/// folder `dir` there, with `env`. The paths filled in from the document
/// are stand-ins here ([`nex_core::ssh`]), and the server's own there.
/// `limits`: what it may open there (crate::restricted).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn remote_script(
    server: &nex_core::ssh::Server,
    dir: &str,
    r: &Resolved,
    env: &[(String, String)],
    limits: Option<&nex_fence::Limits>,
) -> String {
    use nex_core::ssh::{in_dir, login_shell, quote};
    let there = |s: &str| nex_core::there::text_on(server, s);
    let task = Resolved {
        command: there(&r.command),
        args: r.args.iter().map(|a| there(a)).collect(),
        ..r.clone()
    };
    let mut line = String::new();
    for (k, v) in env {
        line.push_str(&format!("export {k}={}; ", quote(&there(v))));
    }
    match &task.shell {
        // a shell the task names
        Some(_) => {
            let argv: Vec<String> = argv(&task, false).iter().map(|a| quote(a)).collect();
            line.push_str(&argv.join(" "));
        }
        None => line.push_str(&command_line(&task, false)),
    }
    let script = in_dir(dir, &format!("{{ {line}\n}}"));
    match limits {
        Some(l) => login_shell(server, &nex_core::there::sh(&l.there(&script))),
        None => login_shell(server, &script),
    }
}

// ---- what the active document offers ----------------------------------------

/// The folder a document's project starts at: the Folder as Workspace
/// root it is in, else its git repository, else its folder.
pub fn project_root(app: &App, path: Option<&Path>) -> Option<PathBuf> {
    let path = path?;
    known_root(app, path).or_else(|| find_root(path))
}

/// [`project_root`] for what is kept: None when the drive does not answer
/// now.
pub fn sure_root(app: &App, path: &Path) -> Option<PathBuf> {
    known_root(app, path).or_else(|| look_for_root(path)?)
}

/// The same as far as it is known without looking at the disk.
pub fn known_root(app: &App, path: &Path) -> Option<PathBuf> {
    if let Some(r) = app
        .panels
        .folders
        .iter()
        .filter(|f| path.starts_with(f))
        .max_by_key(|f| f.components().count())
    {
        return Some(r.clone());
    }
    app.git.root_of(path).map(Path::to_path_buf)
}

/// A folder above `path` with a .zed or .git folder, else its own.
pub fn find_root(path: &Path) -> Option<PathBuf> {
    look_for_root(path).unwrap_or_else(|| path.parent().map(Path::to_path_buf))
}

/// The same; None when the drive does not answer now.
fn look_for_root(path: &Path) -> Option<Option<PathBuf>> {
    let file = path.to_path_buf();
    crate::drives::ask(path, move || root_above(&file))
}

fn root_above(path: &Path) -> Option<PathBuf> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.join(".zed").is_dir() || d.join(".git").exists() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    path.parent().map(Path::to_path_buf)
}

/// The variables of tab `index` (Zed's names), with the caret's line and
/// column, the selection and the outline item the caret is in.
pub fn context(app: &mut App, index: usize) -> Context {
    let mut v = Context::new();
    let di = crate::views::document_index(app, index);
    let root = project_root(app, app.tabs[di].doc.path.as_deref());
    // the outline item the caret is in
    let caret = app.tabs[di].doc.sel.caret;
    if let Some((_, entries)) = crate::breadcrumbs::outline(app, index) {
        if let Some(e) = crate::breadcrumbs::containing(&entries, caret).last() {
            v.insert("ZED_SYMBOL".into(), e.name());
        }
    }
    let tab = &app.tabs[di];
    let doc = &tab.doc;
    let line = doc.line_of(caret);
    v.insert("ZED_ROW".into(), (line + 1).to_string());
    v.insert(
        "ZED_COLUMN".into(),
        (caret - doc.line_start(line) + 1).to_string(),
    );
    let sel = doc.selected_text();
    if !sel.is_empty() {
        v.insert("ZED_SELECTED_TEXT".into(), sel);
    }
    if let Some(path) = &doc.path {
        let s = |p: &Path| p.display().to_string();
        v.insert("ZED_FILE".into(), s(path));
        if let Some(n) = path.file_name() {
            v.insert("ZED_FILENAME".into(), n.to_string_lossy().into_owned());
        }
        if let Some(st) = path.file_stem() {
            v.insert("ZED_STEM".into(), st.to_string_lossy().into_owned());
        }
        if let Some(e) = path.extension() {
            v.insert("ZED_EXT".into(), format!(".{}", e.to_string_lossy()));
        }
        if let Some(d) = path.parent() {
            v.insert("ZED_DIRNAME".into(), s(d));
        }
        if let Some(r) = &root {
            v.insert("ZED_WORKTREE_ROOT".into(), s(r));
            if let Ok(rel) = path.strip_prefix(r) {
                v.insert("ZED_RELATIVE_FILE".into(), s(rel));
                if let Some(d) = rel.parent() {
                    v.insert("ZED_RELATIVE_DIR".into(), s(d));
                }
            }
        }
        let file = path.clone();
        let of_language = move || {
            let mut v = Context::new();
            language_context(&file, &mut v);
            v
        };
        v.extend(crate::drives::ask(path, of_language).unwrap_or_default());
    } else if let Some(r) = root {
        v.insert("ZED_WORKTREE_ROOT".into(), r.display().to_string());
    } else if crate::platform::IS_WEB {
        // the web app runs a new document by its name ("new 1")
        let name = tab.untitled.clone();
        v.insert("ZED_FILE".into(), name.clone());
        v.insert("ZED_FILENAME".into(), name.clone());
        v.insert("ZED_STEM".into(), name);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(place) = v.get("ZED_WORKTREE_ROOT").or_else(|| v.get("ZED_DIRNAME")) {
        if crate::restricted::restricts(app, Path::new(place)) {
            v.insert(RESTRICTED.into(), "1".into());
        }
    }
    // the Python environment picked for the project (Zed's name)
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = app.tabs[di].doc.path.clone() {
        if let Some(env) = crate::python_env::for_file(app, &path) {
            v.insert(
                "ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN".into(),
                crate::python_env::toolchain_command(&env, cfg!(windows)),
            );
        }
    }
    v
}

/// The variables a language's tasks need: for Rust the package and the
/// folder of its `Cargo.toml`, and the module path of the file; for
/// JavaScript the test runner of `package.json`.
fn language_context(path: &Path, v: &mut Context) {
    let mut dir = path.parent();
    while let Some(d) = dir {
        let manifest = d.join("Cargo.toml");
        if let Some(name) = std::fs::read_to_string(&manifest)
            .ok()
            .as_deref()
            .and_then(cargo_package)
        {
            v.insert("ZED_CUSTOM_RUST_PACKAGE".into(), name);
            v.insert(
                "ZED_CUSTOM_RUST_MANIFEST_DIRNAME".into(),
                d.display().to_string(),
            );
            if let Ok(rel) = path.strip_prefix(d) {
                v.insert("ZED_CUSTOM_RUST_MODULE_PATH".into(), rust_module_path(rel));
                if let Some(bin) = rust_bin(rel) {
                    v.insert("ZED_CUSTOM_RUST_BIN_ARGS".into(), bin);
                }
            }
            break;
        }
        if let Ok(text) = std::fs::read_to_string(d.join("package.json")) {
            v.insert(
                "ZED_CUSTOM_JS_TEST_RUNNER".into(),
                js_test_runner(&text).into(),
            );
            v.insert("ZED_CUSTOM_PACKAGE_DIR".into(), d.display().to_string());
            break;
        }
        dir = d.parent();
    }
}

/// `[package] name` of a `Cargo.toml`.
pub fn cargo_package(toml: &str) -> Option<String> {
    let mut in_package = false;
    for line in toml.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_package = l == "[package]";
            continue;
        }
        if in_package {
            if let Some(rest) = l.strip_prefix("name") {
                let rest = rest.trim_start().strip_prefix('=')?.trim();
                return Some(rest.trim_matches('"').trim_matches('\'').to_string());
            }
        }
    }
    None
}

/// The module path of a source file of a crate (`src/a/b.rs`: `a::b`;
/// `lib.rs`, `main.rs` and `mod.rs` name their folder).
pub fn rust_module_path(rel: &Path) -> String {
    let mut parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.first().map(String::as_str) == Some("src") {
        parts.remove(0);
    } else if matches!(
        parts.first().map(String::as_str),
        Some("tests" | "examples" | "benches")
    ) {
        // a target of its own: its modules start from the file
        parts.drain(..parts.len().saturating_sub(1));
    }
    if parts.first().map(String::as_str) == Some("bin") {
        parts.drain(..2.min(parts.len()));
    }
    if let Some(last) = parts.last_mut() {
        let stem = last.trim_end_matches(".rs").to_string();
        *last = stem;
    }
    if matches!(
        parts.last().map(String::as_str),
        Some("mod" | "lib" | "main")
    ) {
        parts.pop();
    }
    if rel.starts_with("tests") || rel.starts_with("examples") || rel.starts_with("benches") {
        parts.clear();
    }
    parts.join("::")
}

/// `--bin <name>` for `src/bin/<name>.rs`, `--example <name>` for an
/// example.
fn rust_bin(rel: &Path) -> Option<String> {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let stem = |s: &str| s.trim_end_matches(".rs").to_string();
    match parts
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["src", "bin", f] => Some(format!("--bin {}", stem(f))),
        ["src", "bin", d, _] => Some(format!("--bin {d}")),
        ["examples", f] => Some(format!("--example {}", stem(f))),
        _ => None,
    }
}

/// The test runner a `package.json` uses: vitest, jest, mocha, else
/// Node's own.
pub fn js_test_runner(package_json: &str) -> &'static str {
    for r in ["vitest", "jest", "mocha", "jasmine"] {
        if package_json.contains(&format!("\"{r}\"")) {
            return r;
        }
    }
    "node"
}

fn def(label: &str, command: &str, args: &[&str], cwd: Option<&str>, tags: &[&str]) -> TaskDef {
    TaskDef {
        label: label.into(),
        command: command.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: cwd.map(str::to_string),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        source: "language".into(),
        ..Default::default()
    }
}

/// The tasks a language brings (zedex's, in short), for the document's
/// language (`rust`, `python`...): those with tags run from runnables.
pub fn language_tasks(lang: &str) -> Vec<TaskDef> {
    let rust_dir = Some("$ZED_CUSTOM_RUST_MANIFEST_DIRNAME");
    let pkg = "$ZED_CUSTOM_RUST_PACKAGE";
    match lang {
        "rust" => vec![
            def(
                "Check (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &["check", "-p", pkg],
                rust_dir,
                &[],
            ),
            def(
                "Check all targets (workspace)",
                "cargo",
                &["check", "--workspace", "--all-targets"],
                rust_dir,
                &[],
            ),
            def(
                "Test (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &["test", "-p", pkg],
                rust_dir,
                &[],
            ),
            def(
                "Run (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &["run", "-p", pkg],
                rust_dir,
                &[],
            ),
            def("Clean", "cargo", &["clean"], rust_dir, &[]),
            def(
                "Test '$ZED_RUNNABLE_SYMBOL' (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &[
                    "test",
                    "-p",
                    pkg,
                    "--",
                    "--nocapture",
                    "--include-ignored",
                    "${ZED_CUSTOM_RUST_TEST_PATH}",
                ],
                rust_dir,
                &["rust-test"],
            ),
            def(
                "Test mod '$ZED_RUNNABLE_SYMBOL' (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &["test", "-p", pkg, "--", "${ZED_CUSTOM_RUST_TEST_PATH}::"],
                rust_dir,
                &["rust-mod-test"],
            ),
            def(
                "Doc tests (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo",
                &["test", "--doc", "-p", pkg, "--", "${ZED_SYMBOL:}"],
                rust_dir,
                &["rust-doc-test"],
            ),
            def(
                "Run main (package: $ZED_CUSTOM_RUST_PACKAGE)",
                "cargo run -p $ZED_CUSTOM_RUST_PACKAGE ${ZED_CUSTOM_RUST_BIN_ARGS:}",
                &[],
                rust_dir,
                &["rust-main"],
            ),
        ],
        "python" => vec![
            def(
                "Run '$ZED_FILENAME'",
                "${ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN:python3}",
                &["$ZED_FILE"],
                Some("$ZED_DIRNAME"),
                &["python-module-main-method"],
            ),
            def(
                "Test file '$ZED_FILENAME' (pytest)",
                "${ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN:python3}",
                &["-m", "pytest", "$ZED_FILE"],
                None,
                &[],
            ),
            def(
                "Test '$ZED_RUNNABLE_SYMBOL' (pytest)",
                "${ZED_CUSTOM_PYTHON_ACTIVE_ZED_TOOLCHAIN:python3}",
                &["-m", "pytest", "$ZED_FILE::${ZED_CUSTOM_PYTHON_TEST_PATH}"],
                None,
                &[
                    "python-pytest-method",
                    "python-pytest-class",
                    "python-unittest-class",
                    "python-unittest-method",
                ],
            ),
        ],
        "go" => vec![
            def(
                "Run package",
                "go",
                &["run", "."],
                Some("$ZED_DIRNAME"),
                &["go-main"],
            ),
            def(
                "Test package",
                "go",
                &["test"],
                Some("$ZED_DIRNAME"),
                &["go-package-test"],
            ),
            def("Test all packages", "go", &["test", "./..."], None, &[]),
            def(
                "Test '$ZED_RUNNABLE_SYMBOL'",
                "go",
                &["test", "-run", "^$ZED_RUNNABLE_SYMBOL$"],
                Some("$ZED_DIRNAME"),
                &["go-test", "go-example", "go-testify-suite"],
            ),
            def(
                "Benchmark '$ZED_RUNNABLE_SYMBOL'",
                "go",
                &[
                    "test",
                    "-benchmem",
                    "-run=^$$",
                    "-bench",
                    "^$ZED_RUNNABLE_SYMBOL$",
                ],
                Some("$ZED_DIRNAME"),
                &["go-benchmark"],
            ),
            def(
                "Fuzz '$ZED_RUNNABLE_SYMBOL'",
                "go",
                &["test", "-fuzz=^$ZED_RUNNABLE_SYMBOL$"],
                Some("$ZED_DIRNAME"),
                &["go-fuzz"],
            ),
            def(
                "Generate",
                "go",
                &["generate"],
                Some("$ZED_DIRNAME"),
                &["go-generate"],
            ),
        ],
        "javascript" | "typescript" | "tsx" => vec![
            def(
                "Run '$ZED_FILENAME' with Node",
                "node",
                &["$ZED_FILE"],
                Some("$ZED_DIRNAME"),
                &[],
            ),
            def(
                "Test '$ZED_RUNNABLE_SYMBOL'",
                "${ZED_CUSTOM_JS_TEST_COMMAND}",
                &[],
                Some("${ZED_CUSTOM_PACKAGE_DIR:$ZED_DIRNAME}"),
                &["js-test"],
            ),
        ],
        "json" => vec![def(
            "npm run $ZED_RUNNABLE_SYMBOL",
            "npm",
            &["run", "$ZED_RUNNABLE_SYMBOL"],
            Some("$ZED_DIRNAME"),
            &["package-script"],
        )],
        "bash" => vec![def(
            "Run '$ZED_FILENAME'",
            "bash",
            &["$ZED_FILE"],
            Some("$ZED_DIRNAME"),
            &["bash-script"],
        )],
        "c" => vec![def(
            "Build and run '$ZED_FILENAME'",
            "cc \"$ZED_FILE\" -o \"$ZED_DIRNAME/$ZED_STEM\" && \"$ZED_DIRNAME/$ZED_STEM\"",
            &[],
            Some("$ZED_DIRNAME"),
            &["c-main"],
        )],
        "cpp" => vec![def(
            "Build and run '$ZED_FILENAME'",
            "c++ \"$ZED_FILE\" -o \"$ZED_DIRNAME/$ZED_STEM\" && \"$ZED_DIRNAME/$ZED_STEM\"",
            &[],
            Some("$ZED_DIRNAME"),
            &["cpp-main"],
        )],
        _ => Vec::new(),
    }
}

/// The variables a runnable adds: `$ZED_RUNNABLE_SYMBOL`, its captures as
/// `$ZED_CUSTOM_<name>`, and the test paths the language tasks use.
pub fn runnable_context(r: &nex_syntax::Runnable, vars: &mut Context) {
    vars.insert("ZED_RUNNABLE_SYMBOL".into(), r.symbol.clone());
    for (k, v) in &r.captures {
        vars.insert(format!("ZED_CUSTOM_{k}"), v.clone());
    }
    // Rust: module path and name (cargo test matches a part of the path)
    let module = vars
        .get("ZED_CUSTOM_RUST_MODULE_PATH")
        .cloned()
        .unwrap_or_default();
    let test = if module.is_empty() {
        r.symbol.clone()
    } else {
        format!("{module}::{}", r.symbol)
    };
    vars.insert("ZED_CUSTOM_RUST_TEST_PATH".into(), test);
    // Python: Class::method for a test in a class
    let class = r
        .captures
        .get("unittest_class_name")
        .or_else(|| r.captures.get("pytest_class_name"))
        .filter(|c| **c != r.symbol);
    let py = match class {
        Some(c) => format!("{c}::{}", r.symbol),
        None => r.symbol.clone(),
    };
    vars.insert("ZED_CUSTOM_PYTHON_TEST_PATH".into(), py);
    // JavaScript: the runner's command for one test
    let name = r.symbol.trim_matches(|c| c == '"' || c == '\'' || c == '`');
    let file = vars.get("ZED_FILE").cloned().unwrap_or_default();
    let q = |s: &str| quote_posix(s);
    let cmd = match vars
        .get("ZED_CUSTOM_JS_TEST_RUNNER")
        .map(String::as_str)
        .unwrap_or("node")
    {
        "vitest" => format!("npx vitest run {} -t {}", q(&file), q(name)),
        "jest" => format!("npx jest {} -t {}", q(&file), q(name)),
        "mocha" => format!("npx mocha {} -g {}", q(&file), q(name)),
        "jasmine" => format!("npx jasmine {} --filter={}", q(&file), q(name)),
        _ => format!("node --test --test-name-pattern={} {}", q(name), q(&file)),
    };
    vars.insert("ZED_CUSTOM_JS_TEST_COMMAND".into(), cmd);
}

/// The `tasks.json` files of a project, in order: the project's
/// `.zed/tasks.json`, its `.vscode/tasks.json`, then NotepadEX's own
/// (for every project).
pub fn task_files(app: &App, root: Option<&Path>) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    let mut roots: Vec<PathBuf> = root.map(Path::to_path_buf).into_iter().collect();
    for f in &app.panels.folders {
        if !roots.contains(f) {
            roots.push(f.clone());
        }
    }
    for r in roots {
        let r = files_root(r);
        out.push((r.join(".zed").join("tasks.json"), false));
        out.push((r.join(".vscode").join("tasks.json"), true));
    }
    out.push((global_tasks_file(), false));
    out
}

/// Where the files of project `root` are read: a dev container's are on
/// this computer.
pub fn files_root(root: PathBuf) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(here) = nex_core::container::mounted_from(&root) {
        return here;
    }
    root
}

pub fn global_tasks_file() -> PathBuf {
    crate::app::config_dir().join("tasks.json")
}

/// Every task of the project's files, and the errors of those that do
/// not read. In the web app, which has no folders: the open documents
/// named `tasks.json`.
pub fn file_tasks(app: &App, root: Option<&Path>) -> (Vec<TaskDef>, Vec<String>) {
    let mut tasks = Vec::new();
    let mut errors = Vec::new();
    if crate::platform::IS_WEB {
        for tab in &app.tabs {
            if tab.name() != "tasks.json" {
                continue;
            }
            let text = tab.doc.text();
            let source = tab.full_name();
            // Zed's list, else VS Code's object
            let parsed = parse_tasks_json(&text, &source)
                .or_else(|e| parse_vscode_tasks(&text, &source).map_err(|_| e));
            match parsed {
                Ok(t) => tasks.extend(t),
                Err(e) => errors.push(format!("{source}: {e}")),
            }
        }
        return (tasks, errors);
    }
    for (path, vscode) in task_files(app, root) {
        let Some(text) = crate::drives::read_to_string(&path) else {
            continue;
        };
        let source = path.display().to_string();
        let parsed = if vscode {
            parse_vscode_tasks(&text, &source)
        } else {
            parse_tasks_json(&text, &source)
        };
        match parsed {
            Ok(t) => tasks.extend(t),
            Err(e) => errors.push(format!("{source}: {e}")),
        }
    }
    (tasks, errors)
}

/// The tasks extensions bring for tab `index`: `languages/<name>/tasks.json`
/// of the enabled extensions whose language the document is in (by its
/// file name, or the language's name), as Zed loads them. Also the errors
/// of those that do not read.
pub fn extension_tasks(app: &App, index: usize) -> (Vec<TaskDef>, Vec<String>) {
    let di = crate::views::document_index(app, index);
    let file = app.tabs[di]
        .doc
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let lang = crate::lsp::language_of(app, di);
    let zed = grammar_of(app, index).map(crate::formatters::zed_language);
    let names = [Some(lang.short_name), Some(lang.name), zed];
    let mut tasks = Vec::new();
    let mut errors = Vec::new();
    for e in app.extensions.store.extensions.iter().filter(|e| e.enabled) {
        for l in &e.languages {
            let by_file = file.as_deref().is_some_and(|f| l.match_len(f).is_some());
            let by_name = names
                .iter()
                .flatten()
                .any(|n| !n.is_empty() && n.eq_ignore_ascii_case(&l.name));
            if !by_file && !by_name {
                continue;
            }
            let path = l.dir.join("tasks.json");
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let source = format!("{} (extension)", e.manifest.name);
            match parse_tasks_json(&text, &source) {
                Ok(t) => tasks.extend(t),
                Err(err) => errors.push(format!("{}: {err}", path.display())),
            }
        }
    }
    (tasks, errors)
}

/// The grammar name of tab `index`'s language (`rust`), if it has one.
fn grammar_of(app: &App, index: usize) -> Option<&'static str> {
    let di = crate::views::document_index(app, index);
    let lang = crate::lsp::language_of(app, di);
    let file = app.tabs[di]
        .doc
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());
    nex_syntax::grammars::for_npp_language(lang, file).map(|g| match g.name {
        // JavaScript is parsed as TSX in zedex, but runs as JavaScript
        "jsonc" => "json",
        n => n,
    })
}

// ---- the web app ---------------------------------------------------------------

/// The programs that run JavaScript files; the web app runs their file
/// in the browser instead.
const JS_RUNTIMES: &[&str] = &["node", "deno", "bun"];

/// What the web app runs for a task: (the JavaScript, its name, whether
/// to show its value). A task that runs `node` (`deno`, `bun`) on an open
/// document runs that document's text; any other one-off command is
/// JavaScript itself, its value shown as a browser console shows it.
/// `None`: the browser cannot run it.
pub fn web_script(app: &App, task: &Resolved) -> Option<(String, String, bool)> {
    script_of(task, |file| {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let tab = app
            .tabs
            .iter()
            .find(|t| t.full_name() == file)
            .or_else(|| app.tabs.iter().find(|t| t.name() == name))?;
        Some((tab.doc.text(), tab.name()))
    })
}

/// [`web_script`], with `open` giving the text and name of the open
/// document a path or name stands for.
fn script_of(
    task: &Resolved,
    open: impl Fn(&str) -> Option<(String, String)>,
) -> Option<(String, String, bool)> {
    let words: Vec<String> = task
        .command
        .split_whitespace()
        .map(str::to_string)
        .chain(task.args.iter().cloned())
        .collect();
    let unquote = |w: &str| w.trim_matches(|c| c == '"' || c == '\'').to_string();
    let program = words.first().map(|w| {
        let w = unquote(w);
        let name = w.rsplit(['/', '\\']).next().unwrap_or(&w).to_string();
        name.trim_end_matches(".exe").to_ascii_lowercase()
    });
    if program.as_deref().is_some_and(|p| JS_RUNTIMES.contains(&p)) {
        // the first word that is not an option or deno's "run"
        let file = words[1..]
            .iter()
            .map(|w| unquote(w))
            .find(|w| !w.starts_with('-') && w != "run")?;
        let (text, name) = open(&file)?;
        return Some((text, name, false));
    }
    let command = task.one_off.as_ref()?;
    Some((command.clone(), "one-off".into(), true))
}

/// Whether the web app can run a task.
fn web_runnable(app: &App, task: &Resolved) -> bool {
    task.command.is_empty() || web_script(app, task).is_some()
}

/// Tasks in the web app: JavaScript in a worker of the browser, its
/// console's lines in a tab of its own ("Task: <label>"), one task at a
/// time.
#[cfg(target_arch = "wasm32")]
mod web {
    use super::{Ended, Resolved, Reveal};
    use crate::app::App;
    use std::cell::RefCell;

    /// What the worker said: (run, kind, text); kind 0 is a line of
    /// output, 1 the end, 2 an error.
    type Event = (u32, u32, String);

    struct Run {
        id: u32,
        /// The tab the output goes to.
        tab: u64,
        label: String,
        worker: wasm_bindgen::JsValue,
        finished: bool,
        /// Kept alive while the worker may call it.
        _deliver: wasm_bindgen::closure::Closure<dyn FnMut(u32, String)>,
    }

    thread_local! {
        static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
        static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
        static NEXT: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    }

    pub fn running() -> bool {
        RUN.with(|r| r.borrow().as_ref().is_some_and(|r| !r.finished))
    }

    /// Stops the worker. Whether a task was running.
    pub fn stop() -> bool {
        RUN.with(|r| {
            let mut r = r.borrow_mut();
            let was = r.as_ref().is_some_and(|r| !r.finished);
            if let Some(run) = r.as_mut() {
                crate::platform::stop_script(&run.worker);
                if !run.finished {
                    run.finished = true;
                    EVENTS.with(|e| e.borrow_mut().push((run.id, 2, "Stopped".into())));
                }
            }
            was
        })
    }

    /// Whether run `id` is the last one: there is one at a time.
    pub fn is_current(id: u64) -> bool {
        RUN.with(|r| r.borrow().as_ref().is_some_and(|r| r.id as u64 == id))
    }

    pub fn run(app: &mut App, ctx: &egui::Context, task: &Resolved) -> Result<u64, String> {
        let (code, name, echo) = super::web_script(app, task).ok_or(
            "the web app runs JavaScript only: a one-off command, or node with an open document",
        )?;
        // one at a time: the last one ends
        stop();
        RUN.with(|r| r.borrow_mut().take());
        let title = format!("Task: {}", task.label);
        let i = match app
            .tabs
            .iter()
            .position(|t| t.doc.path.is_none() && t.untitled == title)
        {
            Some(i) => i,
            None => {
                app.push_tab(nex_core::Document::new(), title);
                app.tabs.len() - 1
            }
        };
        let doc = &mut app.tabs[i].doc;
        doc.set_text(&format!("▶ {}\n", super::command_line(task, false)));
        doc.mark_clean();
        let tab = app.tabs[i].id;
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        let repaint = ctx.clone();
        let deliver = wasm_bindgen::closure::Closure::<dyn FnMut(u32, String)>::new(
            move |kind: u32, text: String| {
                EVENTS.with(|e| e.borrow_mut().push((id, kind, text)));
                repaint.request_repaint();
            },
        );
        let worker = crate::platform::run_script(&code, &name, echo, deliver.as_ref());
        RUN.with(|r| {
            *r.borrow_mut() = Some(Run {
                id,
                tab,
                label: task.label.clone(),
                worker,
                finished: false,
                _deliver: deliver,
            })
        });
        if task.reveal != Reveal::Never {
            let active = app.active;
            app.activate(i);
            if task.reveal == Reveal::NoFocus && active < app.tabs.len() {
                app.activate(active);
            }
        }
        Ok(id as u64)
    }

    /// Once a frame: the worker's output into its tab. Returns the tasks
    /// that ended.
    pub fn poll(app: &mut App) -> Vec<Ended> {
        let mut ended = Vec::new();
        let events = EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()));
        for (id, kind, text) in events {
            let Some((tab, label)) = RUN.with(|r| {
                let mut r = r.borrow_mut();
                let run = r.as_mut().filter(|r| r.id == id)?;
                if kind != 0 {
                    run.finished = true;
                }
                Some((run.tab, run.label.clone()))
            }) else {
                continue;
            };
            let line = match kind {
                0 => format!("{text}\n"),
                1 => "✓ Finished\n".to_string(),
                _ => format!("{text}\n✗ Failed\n"),
            };
            if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
                let end = t.doc.len_chars();
                t.doc.replace_range(end, end, &line);
                t.doc.mark_clean();
                t.view.reveal_caret = true;
            }
            if kind != 0 {
                ended.push((id as u64, label, (kind != 1) as i32));
            }
        }
        ended
    }
}

/// A task that ended: the id it was started with, its label and exit code.
type Ended = (u64, String, i32);

// ---- the session's tasks ------------------------------------------------------

/// The tasks offered and the last one run.
#[derive(Default)]
pub struct Tasks {
    /// The last task run, for Rerun Last Task.
    pub last: Option<Resolved>,
    /// The tasks running, with those they wait for.
    runs: runs::Runs,
    /// Labels run, the latest first (they come first in the list).
    pub recent: Vec<String>,
    /// The one-off commands run, the latest first: offered again with
    /// the recent tasks, as Zed does.
    pub one_offs: Vec<String>,
    /// The palette's `!` list, and what each row runs.
    pub offered: Vec<Resolved>,
    offered_for: Option<(u64, u64, usize)>,
    /// Each tab's runnables: revision and whether it was being typed in, and line to what runs there.
    runnables: std::collections::HashMap<u64, ((u64, bool), Runnables)>,
}

/// The runnables of a document by line.
type Runnables = std::sync::Arc<Vec<(usize, nex_syntax::Runnable)>>;

/// The runnables of tab `index` by line, kept for its revision.
fn runnables_of(app: &mut App, index: usize) -> Runnables {
    let di = crate::views::document_index(app, index);
    let (id, rev) = (app.tabs[di].id, app.tabs[di].doc.revision());
    let busy = app.pace.busy(id, &app.tabs[di].doc);
    if let Some((r, list)) = app.tasks.runnables.get(&id) {
        if *r == (rev, busy) {
            return list.clone();
        }
    }
    let lang = crate::lsp::language_of(app, di);
    let tab = &app.tabs[di];
    let ask = crate::syntax::Ask::drawing(busy);
    let found = app.syntax.runnables(tab.id, lang, &tab.doc, ask);
    // those of the text before are asked for again
    let done = busy || found.as_ref().is_none_or(|(_, new)| *new);
    let list: Vec<(usize, nex_syntax::Runnable)> = found
        .map(|(items, _)| {
            items
                .iter()
                .map(|r| {
                    let line = tab.doc.line_of(tab.doc.offset_to_char(r.run.start));
                    (line, r.clone())
                })
                .collect()
        })
        .unwrap_or_default();
    let list = std::sync::Arc::new(list);
    if done {
        app.tasks.runnables.insert(id, ((rev, busy), list.clone()));
    }
    list
}

/// The tasks for a runnable: those whose tags it has, from the files
/// first, then the language's.
fn tasks_for_runnable(app: &mut App, index: usize, r: &nex_syntax::Runnable) -> Vec<Resolved> {
    let mut vars = context(app, index);
    runnable_context(r, &mut vars);
    let root = vars.get("ZED_WORKTREE_ROOT").map(PathBuf::from);
    let (files, _) = file_tasks(app, root.as_deref());
    let (extensions, _) = extension_tasks(app, index);
    let lang = grammar_of(app, index).unwrap_or("");
    files
        .into_iter()
        .chain(extensions)
        .chain(language_tasks(lang))
        .filter(|d| d.tags.iter().any(|t| r.tags.contains(t)))
        .filter_map(|d| resolve(&d, &vars))
        .collect()
}

/// Every task that can run for tab `index` now: recent ones first (the
/// one-off commands among them), then the project's files, the
/// extensions', then the language's (without tags). Also how many are
/// recent, and the errors of the files that do not read. The web app
/// offers only what it can run.
pub fn offered(app: &mut App, index: usize) -> (Vec<Resolved>, usize, Vec<String>) {
    let vars = context(app, index);
    let root = vars.get("ZED_WORKTREE_ROOT").map(PathBuf::from);
    let (files, mut errors) = file_tasks(app, root.as_deref());
    let (extensions, ext_errors) = extension_tasks(app, index);
    errors.extend(ext_errors);
    let lang = grammar_of(app, index).unwrap_or("");
    let one_offs: Vec<Resolved> = app
        .tasks
        .one_offs
        .iter()
        .filter_map(|c| {
            let mut r = resolve(&one_off_def(c), &vars)?;
            r.one_off = Some(c.clone());
            Some(r)
        })
        .collect();
    let mut list: Vec<Resolved> = one_offs
        .into_iter()
        .chain(
            files
                .into_iter()
                .chain(extensions)
                .chain(
                    language_tasks(lang)
                        .into_iter()
                        .filter(|d| d.tags.is_empty()),
                )
                .filter_map(|d| resolve(&d, &vars)),
        )
        .collect();
    // the runnable at the caret, too
    let line = {
        let di = crate::views::document_index(app, index);
        let d = &app.tabs[di].doc;
        d.line_of(d.sel.caret)
    };
    if let Some((_, r)) = runnables_of(app, index).iter().rfind(|(l, _)| *l <= line) {
        for t in tasks_for_runnable(app, index, r) {
            list.insert(0, t);
        }
    }
    if crate::platform::IS_WEB {
        list.retain(|t| web_runnable(app, t));
    }
    let mut seen = std::collections::HashSet::new();
    list.retain(|t| seen.insert(t.label.clone()));
    let recent = &app.tasks.recent;
    let position = |t: &Resolved| recent.iter().position(|l| *l == t.label);
    list.sort_by_key(|t| position(t).unwrap_or(usize::MAX));
    let recent_count = list.iter().take_while(|t| position(t).is_some()).count();
    (list, recent_count, errors)
}

/// Keeps a task run as the last one, and with the recent ones when
/// `history` (Zed's tasks run "without history" are not).
fn remember(app: &mut App, task: &Resolved, history: bool) {
    if history {
        app.tasks.recent.retain(|l| *l != task.label);
        app.tasks.recent.insert(0, task.label.clone());
        app.tasks.recent.truncate(20);
        if let Some(c) = &task.one_off {
            app.tasks.one_offs.retain(|o| o != c);
            app.tasks.one_offs.insert(0, c.clone());
            app.tasks.one_offs.truncate(20);
        }
    }
    app.tasks.last = Some(task.clone());
    app.tasks.offered_for = None;
}

/// Runs a resolved task, after those it depends on, kept with the recent
/// ones when `history`.
pub fn run_task_with(app: &mut App, ctx: &egui::Context, task: Resolved, history: bool) {
    let others = if task.depends_on.is_empty() {
        Vec::new()
    } else {
        with_labels(app, app.active.min(app.tabs.len().saturating_sub(1)))
    };
    let jobs = match runs::plan(&task, &others, crate::platform::IS_WEB) {
        Ok(jobs) => jobs,
        Err(e) => {
            app.notify(ctx, e);
            return;
        }
    };
    if runs::begin(app, ctx, jobs) {
        remember(app, &task, history);
    }
}

/// The tasks others can depend on: the project's files' (and those for
/// every project), the extensions' and the language's.
fn with_labels(app: &mut App, index: usize) -> Vec<Resolved> {
    let vars = context(app, index);
    let root = vars.get("ZED_WORKTREE_ROOT").map(PathBuf::from);
    let lang = language_tasks(grammar_of(app, index).unwrap_or(""));
    let (files, _) = file_tasks(app, root.as_deref());
    let (extensions, _) = extension_tasks(app, index);
    let defs = files.into_iter().chain(extensions).chain(lang);
    defs.filter_map(|d| resolve(&d, &vars)).collect()
}

/// The variables of the active file's Python environment and toolchains,
/// for the tasks started from it.
#[cfg(not(target_arch = "wasm32"))]
fn project_vars(app: &mut App) -> Vec<(String, String)> {
    let path = app.tab().doc.path.clone();
    crate::toolchains::activated_for(app, path.as_deref())
}

/// Starts a task in a terminal of its own (in the web app, in a worker of
/// the browser), as a part of `run`. Returns the id it ends with.
#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut App, ctx: &egui::Context, run: u64, task: &Resolved) -> Result<u64, String> {
    crate::saving::wait_all(app);
    let windows = cfg!(windows);
    let line = command_line(task, windows);
    let mut env = task.env.clone();
    // a task of a remote folder runs on its server
    let mut program = argv(task, windows);
    let mut cwd = task.cwd.clone();
    let there = cwd.as_deref().and_then(nex_core::ssh::locate);
    if there.is_some() && crate::terminal::container_starting(cwd.as_deref()) {
        return Err(crate::terminal::CONTAINER_STARTING.into());
    }
    let places = [task.project.as_deref(), cwd.as_deref()];
    let places: Vec<&Path> = places.into_iter().flatten().collect();
    let limits = match (&there, &cwd) {
        (Some((server, _)), _) => crate::restricted::limits_there(app, server, &places)?,
        (None, Some(_)) => {
            let tools = match &task.project {
                Some(p) => crate::toolchains::activated(app, p),
                None => Vec::new(),
            };
            crate::restricted::limits(app, &places, &tools)?
        }
        (None, None) => None,
    };
    if let Some((server, dir)) = &there {
        let script = remote_script(server, dir, task, &env, limits.as_ref());
        program = crate::terminal::remote_argv(server, &script);
        (cwd, env) = (None, Vec::new());
    }
    // (filled in before Restricted Mode was turned on)
    if limits.is_some() && task.secret {
        return Err("The task has a key of your environment in it, which Restricted Mode keeps from it. Choose it in Run > Run Task again.".into());
    }
    let recording = crate::profiler::take(app, task);
    if let Some(r) = &recording {
        if limits.is_some() {
            crate::profiler::missing(app, crate::profiler::restricted());
            return Err("Restricted Mode keeps the profiler out".into());
        }
        r.env(&mut env);
        r.wrap(&mut program, &words(task));
    }
    let (id, new) = crate::terminal::spawn_task(
        app,
        ctx,
        &task.label,
        &line,
        program,
        cwd,
        env,
        limits,
        there.map(|(server, _)| server),
        task.reveal,
        task.hide,
        task.use_new_terminal,
        task.allow_concurrent_runs,
    )
    .map_err(|e| format!("The task could not start: {e}"))?;
    match recording {
        Some(r) if new => crate::profiler::started(app, id, task, r),
        Some(_) => app.notify(ctx, "It is running already: stop it to profile it"),
        None => {}
    }
    if new {
        if let Err(e) = crate::build_errors::started(app, run, id, task) {
            app.notify(ctx, format!("Task \"{}\": {e}", task.label));
        }
    }
    Ok(id)
}

#[cfg(target_arch = "wasm32")]
fn start(app: &mut App, ctx: &egui::Context, _run: u64, task: &Resolved) -> Result<u64, String> {
    web::run(app, ctx, task).map_err(|e| format!("The task could not start: {e}"))
}

/// Runs a resolved task, kept with the recent ones.
pub fn run_task(app: &mut App, ctx: &egui::Context, task: Resolved) {
    run_task_with(app, ctx, task, true);
}

/// Runs commands of NotepadEX itself for `project`, one after the other, each
/// with its label. Gives the number [`crate::python_packages::ended`] hears
/// of; None when the first could not start.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_steps(
    app: &mut App,
    ctx: &egui::Context,
    project: &Path,
    env: &[(String, String)],
    steps: Vec<(String, Vec<String>)>,
) -> Option<u64> {
    let task = |(label, argv): (String, Vec<String>)| {
        let (program, args) = argv.split_first()?;
        let mut task = resolve(&one_off_def(""), &Context::new())?;
        task.label = label;
        task.command = program_here(program);
        task.args = args.to_vec();
        task.env = env.to_vec();
        task.cwd = Some(project.to_path_buf());
        task.project = Some(project.to_path_buf());
        task.reveal = Reveal::NoFocus;
        task.hide = Hide::OnSuccess;
        Some(task)
    };
    let steps: Vec<Resolved> = steps.into_iter().filter_map(task).collect();
    let started = runs::begin(app, ctx, runs::in_a_row(steps));
    started.then(|| app.tasks.runs.last_id())
}

/// `program` as the system's shell runs it, its path quoted when needed.
#[cfg(not(target_arch = "wasm32"))]
pub fn program_here(program: &str) -> String {
    if !cfg!(windows) {
        return quote_posix(program);
    }
    let quoted = quote_powershell(program);
    if quoted == program {
        quoted
    } else {
        // a quoted program is run with PowerShell's call operator
        format!("& {quoted}")
    }
}

/// Runs `command`, typed in the task modal, as a one-off task with the
/// active document's variables.
pub fn run_one_off(app: &mut App, ctx: &egui::Context, command: &str, history: bool) {
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let vars = context(app, index);
    match resolve(&one_off_def(command), &vars) {
        Some(mut task) => {
            task.one_off = Some(command.to_string());
            run_task_with(app, ctx, task, history);
        }
        None => app.notify(ctx, "The command uses a variable that has no value here"),
    }
}

/// The command line of the task modal's row `i` (Zed's Tab).
pub fn offered_command(app: &App, i: usize) -> Option<String> {
    let t = app.tasks.offered.get(i)?;
    if t.command.is_empty() {
        return None;
    }
    Some(match &t.one_off {
        Some(c) => c.clone(),
        None => command_line(t, cfg!(windows)),
    })
}

/// Forgets recent task `i` of the task modal (and the one-off command
/// it is).
pub fn forget_recent(app: &mut App, i: usize) {
    let Some(t) = app.tasks.offered.get(i).cloned() else {
        return;
    };
    app.tasks.recent.retain(|l| *l != t.label);
    if let Some(c) = &t.one_off {
        app.tasks.one_offs.retain(|o| o != c);
    }
    app.tasks.offered_for = None;
}

/// Whether a command of [`MENU`] can be used now.
pub fn enabled(app: &App, id: i32) -> bool {
    match id {
        #[cfg(not(target_arch = "wasm32"))]
        CMD_TASK_STOP => !crate::terminal::running_tasks(app).is_empty(),
        #[cfg(target_arch = "wasm32")]
        CMD_TASK_STOP => web::running(),
        #[cfg(not(target_arch = "wasm32"))]
        CMD_TASK_CLEAR_ERRORS => crate::build_errors::any(app),
        #[cfg(target_arch = "wasm32")]
        CMD_TASK_CLEAR_ERRORS => false,
        // the web app has no runnables (it runs no tests)
        CMD_TASK_RUNNABLE => !crate::platform::IS_WEB,
        _ => {
            let _ = app;
            true
        }
    }
}

/// Whether tasks run or wait for others to end.
#[cfg(not(target_arch = "wasm32"))]
pub fn busy(app: &App) -> bool {
    app.tasks.runs.busy()
}

/// The task of the runnable at the caret or above it, else the first one
/// that runs the file.
#[cfg(not(target_arch = "wasm32"))]
pub fn at_caret(app: &mut App) -> Option<Resolved> {
    if app.tabs.is_empty() {
        return None;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let di = crate::views::document_index(app, index);
    let line = app.tabs[di].doc.line_of(app.tabs[di].doc.sel.caret);
    let runnables = runnables_of(app, index);
    // (a `main` further down is still what the file is for)
    let above = runnables.iter().rev().filter(|(l, _)| *l <= line);
    let is_main = |r: &nex_syntax::Runnable| r.tags.iter().any(|t| t.contains("main"));
    let below = runnables.iter().filter(|(l, r)| *l > line && is_main(r));
    let order: Vec<nex_syntax::Runnable> = above.chain(below).map(|(_, r)| r.clone()).collect();
    for r in &order {
        if let Some(t) = tasks_for_runnable(app, index, r).into_iter().next() {
            return Some(t);
        }
    }
    let lang = grammar_of(app, index).unwrap_or("");
    let vars = context(app, index);
    language_tasks(lang)
        .iter()
        .filter(|d| d.label.starts_with("Run '"))
        .find_map(|d| resolve(d, &vars))
}

/// Runs the task of the runnable on `line` of tab `index` (the first
/// that fits, as Zed's run button does).
pub fn run_runnable_at(app: &mut App, ctx: &egui::Context, index: usize, line: usize) {
    for (_, r) in runnables_of(app, index).iter().filter(|(l, _)| *l == line) {
        if let Some(t) = tasks_for_runnable(app, index, r).into_iter().next() {
            run_task(app, ctx, t);
            return;
        }
    }
    app.notify(ctx, "No task runs here");
}

/// Opens (or makes) a `tasks.json` with an example task.
fn edit(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    if crate::drives::refuses(app, &path) {
        return;
    }
    if !path.exists() {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let example = "// Tasks of this project, in Zed's format: Run > Run Task… lists them.\n\
// Variables: $ZED_FILE, $ZED_FILENAME, $ZED_DIRNAME, $ZED_STEM, $ZED_RELATIVE_FILE,\n\
// $ZED_WORKTREE_ROOT, $ZED_ROW, $ZED_COLUMN, $ZED_SYMBOL, $ZED_SELECTED_TEXT,\n\
// with a default: ${ZED_SELECTED_TEXT:nothing}\n\
[\n  {\n    \"label\": \"Example task\",\n    \"command\": \"echo\",\n    \"args\": [\"$ZED_FILENAME\", \"line\", \"$ZED_ROW\"],\n    // \"cwd\": \"$ZED_WORKTREE_ROOT\",\n    // \"env\": { \"NAME\": \"value\" },\n    // \"use_new_terminal\": false,\n    // \"allow_concurrent_runs\": false,\n    // \"reveal\": \"always\",       // or \"no_focus\", \"never\"\n    // \"hide\": \"never\",          // or \"always\", \"on_success\"\n    // \"depends_on\": [\"Build\"],  // tasks that run first\n    // \"problem_matcher\": [],    // do not underline its errors\n    // \"tags\": [\"rust-test\"]     // run from these runnables' ▶ too\n  }\n]\n";
        if let Err(e) = nex_core::safe_write::write(&path, example) {
            app.notify(ctx, format!("{}: {e}", path.display()));
            return;
        }
    }
    app.open_path(&path);
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if app.tabs.is_empty() {
        return;
    }
    if crate::platform::IS_WEB && !enabled(app, id) && id != CMD_TASK_STOP {
        app.notify(
            ctx,
            "The web app runs no tests or programs, only JavaScript",
        );
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    match id {
        CMD_TASK_SPAWN => app.palette.show("!"),
        CMD_TASK_RERUN => match app.tasks.last.clone() {
            Some(t) => run_task(app, ctx, t),
            None => app.palette.show("!"),
        },
        CMD_TASK_RUNNABLE => {
            let di = crate::views::document_index(app, index);
            let line = app.tabs[di].doc.line_of(app.tabs[di].doc.sel.caret);
            let at = runnables_of(app, index)
                .iter()
                .filter(|(l, _)| *l <= line)
                .map(|(l, _)| *l)
                .next_back();
            match at {
                Some(l) => run_runnable_at(app, ctx, index, l),
                None => app.notify(ctx, "No test or main function above the caret"),
            }
        }
        CMD_TASK_STOP => {
            #[cfg(not(target_arch = "wasm32"))]
            let stopped = crate::terminal::stop_task(app);
            #[cfg(target_arch = "wasm32")]
            let stopped = web::stop();
            if !stopped {
                app.notify(ctx, "No task is running");
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        CMD_TASK_CLEAR_ERRORS => crate::build_errors::clear(app),
        CMD_TASK_EDIT | CMD_TASK_EDIT_GLOBAL if crate::platform::IS_WEB => {
            // no folders: a document named tasks.json holds them
            match app.tabs.iter().position(|t| t.name() == "tasks.json") {
                Some(i) => app.activate(i),
                None => {
                    app.push_tab(nex_core::Document::new(), "tasks.json".into());
                    let i = app.tabs.len() - 1;
                    app.tabs[i].doc.insert(WEB_EXAMPLE);
                    app.activate(i);
                }
            }
        }
        CMD_TASK_EDIT => {
            let di = crate::views::document_index(app, index);
            let root = project_root(app, app.tabs[di].doc.path.as_deref())
                .or_else(|| app.panels.folders.first().cloned());
            match root {
                Some(r) => edit(app, ctx, files_root(r).join(".zed").join("tasks.json")),
                None => app.notify(
                    ctx,
                    "Save the document, or open a folder as workspace, to have project tasks",
                ),
            }
        }
        CMD_TASK_EDIT_GLOBAL => edit(app, ctx, global_tasks_file()),
        _ => {}
    }
}

/// The `tasks.json` the web app starts: tasks it can run.
const WEB_EXAMPLE: &str = "// Tasks of the web app, in Zed's format: Run > Run Task… lists them.\n\
// The browser runs JavaScript only: `node` (or `deno`, `bun`) runs an open\n\
// .js document, by its name.\n\
[\n  {\n    \"label\": \"Run $ZED_FILENAME\",\n    \"command\": \"node\",\n    \"args\": [\"$ZED_FILE\"]\n  }\n]\n";

/// Once a frame: the palette's `!` list, the runnables of the visible
/// tabs for their ▶, and the tasks that ended.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.tabs.is_empty() {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    let ended = web::poll(app);
    #[cfg(not(target_arch = "wasm32"))]
    let ended = {
        crate::build_errors::poll(app, ctx);
        crate::terminal::poll_tasks(app)
    };
    runs::advance(app, ctx, ended);
    let ids: std::collections::HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.tasks.runnables.retain(|id, _| ids.contains(id));
    // the ▶ of the tabs on screen
    for v in crate::views::view_ids(app) {
        let Some(index) = crate::views::shown_in(app, v) else {
            continue;
        };
        // the requests of a .http file (in the web app too)
        let requests = crate::http_client::request_lines(app, index);
        let is_http = requests.is_some();
        let lines: std::collections::BTreeSet<usize> = if let Some(lines) = requests {
            lines
        } else if crate::platform::IS_WEB {
            Default::default()
        } else {
            runnables_of(app, index).iter().map(|(l, _)| *l).collect()
        };
        let view = &mut app.tabs[index].view;
        let marks = (!lines.is_empty()).then(|| std::sync::Arc::new(lines));
        if view.runnables != marks {
            view.runnables = marks;
        }
        if let Some(line) = view.runnable_clicked.take() {
            if is_http {
                crate::http_client::send_at(app, ctx, index, line);
                continue;
            }
            if crate::test_explorer::margin_clicked(app, ctx, index, line) {
                continue;
            }
            run_runnable_at(app, ctx, index, line);
        }
    }
    // the palette's list
    if app.palette.open && app.palette.query.starts_with('!') {
        let index = app.active.min(app.tabs.len() - 1);
        let di = crate::views::document_index(app, index);
        let key = (
            app.tabs[di].id,
            app.tabs[di].doc.revision(),
            app.tabs[di].doc.sel.caret,
        );
        if app.tasks.offered_for != Some(key) {
            let (list, recent, errors) = offered(app, index);
            app.palette.tasks = Some(
                list.iter()
                    .map(|t| crate::palette::SymbolEntry {
                        label: t.label.clone(),
                        detail: match t.command.is_empty() {
                            true => t.depends_on.join(", "),
                            false => command_line(t, cfg!(windows)),
                        },
                    })
                    .chain(errors.into_iter().map(|e| crate::palette::SymbolEntry {
                        label: "tasks.json could not be read".into(),
                        detail: e,
                    }))
                    .collect(),
            );
            app.palette.tasks_recent = recent;
            app.tasks.offered = list;
            // (the tasks of a drive that does not answer yet come later)
            let path = app.tabs[di].doc.path.as_deref();
            let silent = path.is_some_and(crate::drives::is_silent);
            app.tasks.offered_for = (!silent).then_some(key);
        }
    } else {
        app.tasks.offered_for = None;
    }
}

/// The palette's `!` row `i` was chosen.
pub fn run_offered(app: &mut App, ctx: &egui::Context, i: usize, history: bool) {
    if let Some(t) = app.tasks.offered.get(i).cloned() {
        #[cfg(not(target_arch = "wasm32"))]
        if crate::profiler::picked(app, ctx, &t) {
            return;
        }
        run_task_with(app, ctx, t, history);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Context {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn jsonc_comments_and_trailing_commas() {
        let t = "// tasks\n[\n  { \"label\": \"a // not a comment\", /* x */ \"command\": \"ls\", },\n]\n";
        let v: Value = serde_json::from_str(&strip_jsonc(t)).unwrap();
        assert_eq!(v[0]["label"], "a // not a comment");
        assert_eq!(v[0]["command"], "ls");
    }

    #[test]
    fn zed_tasks_json() {
        let t = r#"[
          {"label": "Build", "command": "make", "args": ["-j", 4], "env": {"CC": "clang"},
           "cwd": "$ZED_WORKTREE_ROOT", "reveal": "no_focus", "hide": "on_success",
           "use_new_terminal": true, "allow_concurrent_runs": true, "tags": ["c-main"],
           "shell": {"with_arguments": {"program": "bash", "args": ["-lc"]}}},
          {"label": "no command"}
        ]"#;
        let list = parse_tasks_json(t, "x").unwrap();
        assert_eq!(list.len(), 1);
        let b = &list[0];
        assert_eq!(b.args, ["-j", "4"]);
        assert_eq!(b.env["CC"], "clang");
        assert_eq!(b.reveal, Reveal::NoFocus);
        assert_eq!(b.hide, Hide::OnSuccess);
        assert!(b.use_new_terminal && b.allow_concurrent_runs);
        assert_eq!(b.tags, ["c-main"]);
        assert_eq!(
            b.shell.as_deref(),
            Some(&["bash".to_string(), "-lc".to_string()][..])
        );
        assert!(parse_tasks_json("{}", "x").is_err());
    }

    #[test]
    fn vscode_tasks_are_converted() {
        let t = r#"{"version": "2.0.0", "tasks": [
            {"label": "lint", "type": "shell", "command": "eslint ${file}",
             "args": ["--cwd", "${workspaceFolder}"], "options": {"cwd": "${fileDirname}",
             "env": {"HOME2": "${env:HOME}"}}}
        ]}"#;
        let list = parse_vscode_tasks(t, "x").unwrap();
        assert_eq!(list[0].command, "eslint ${ZED_FILE}");
        assert_eq!(list[0].args[1], "${ZED_WORKTREE_ROOT}");
        assert_eq!(list[0].cwd.as_deref(), Some("${ZED_DIRNAME}"));
        assert_eq!(list[0].env["HOME2"], "${HOME}");
    }

    #[test]
    fn tasks_that_run_others() {
        let t = r#"[{"label": "All", "depends_on": ["Lint", "Build $ZED_STEM"]},
            {"label": "One", "command": "x", "depends_on": "Lint", "depends_order": "parallel",
             "background": true, "problem_matcher": {"fileLocation": ["relative", "$ZED_DIRNAME"],
             "pattern": {"regexp": "^$ZED_STEM$"}}}]"#;
        let list = parse_tasks_json(t, "x").unwrap();
        assert!(list[0].command.is_empty() && list[0].in_sequence);
        assert!(list[1].background && !list[1].in_sequence);
        let v = vars(&[("ZED_STEM", "a"), ("ZED_DIRNAME", "/p")]);
        let r = resolve(&list[0], &v).unwrap();
        assert_eq!(r.depends_on, ["Lint", "Build a"]);
        let m = resolve(&list[1], &v).unwrap().problem_matcher;
        assert_eq!(m["fileLocation"][1], "/p");
        assert_eq!(m["pattern"]["regexp"], "^$ZED_STEM$");
        // VS Code's: all at once unless it says otherwise
        let t = r#"{"tasks": [{"label": "all", "dependsOn": ["a", "b"]},
            {"label": "b", "command": "b", "dependsOn": "a", "dependsOrder": "sequence",
             "problemMatcher": {"fileLocation": ["relative", "${workspaceFolder}/x"]}},
            {"type": "npm"}]}"#;
        let list = parse_vscode_tasks(t, "x").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].depends_on, ["a", "b"]);
        assert!(!list[0].in_sequence && list[1].in_sequence);
        assert_eq!(
            list[1].problem_matcher["fileLocation"][1],
            "${ZED_WORKTREE_ROOT}/x"
        );
    }

    #[test]
    fn variables_and_defaults() {
        let v = vars(&[("ZED_FILE", "/a/b.rs"), ("ZED_ROW", "3")]);
        assert_eq!(substitute("$ZED_FILE:$ZED_ROW", &v).unwrap(), "/a/b.rs:3");
        assert_eq!(substitute("${ZED_FILE}x", &v).unwrap(), "/a/b.rsx");
        assert_eq!(substitute("${ZED_SELECTED_TEXT:none}", &v).unwrap(), "none");
        assert_eq!(
            substitute("${ZED_SELECTED_TEXT:$ZED_ROW}", &v).unwrap(),
            "3"
        );
        assert_eq!(substitute("${ZED_SELECTED_TEXT:}", &v).unwrap(), "");
        assert_eq!(substitute("cost $$5", &v).unwrap(), "cost $5");
        assert_eq!(substitute("a $ b", &v).unwrap(), "a $ b");
        assert!(substitute("$ZED_SELECTED_TEXT", &v).is_none());
        // a task with a variable that has no value is not offered
        let d = TaskDef {
            label: "x".into(),
            command: "echo".into(),
            args: vec!["$ZED_SYMBOL".into()],
            ..Default::default()
        };
        assert!(resolve(&d, &v).is_none());
    }

    #[test]
    fn keys_stay_out_of_restricted_tasks() {
        std::env::set_var("NEX_TEST_TASK_TOKEN", "t0p");
        let def = TaskDef {
            command: "a$NEX_TEST_TASK_TOKEN".into(),
            args: vec!["${NEX_TEST_TASK_TOKEN:none}".into()],
            ..Default::default()
        };
        let mut v = Context::new();
        let t = resolve(&def, &v).unwrap();
        assert_eq!((t.command.as_str(), t.args[0].as_str()), ("at0p", "t0p"));
        assert!(t.secret);
        v.insert(RESTRICTED.into(), "1".into());
        let t = resolve(&def, &v).unwrap();
        assert_eq!((t.command.as_str(), t.args[0].as_str()), ("a", "none"));
        assert!(!t.secret);
    }

    #[test]
    fn resolving_and_command_lines() {
        let v = vars(&[("ZED_FILE", "/p/it's here.txt"), ("ZED_DIRNAME", "/p")]);
        let d = TaskDef {
            label: "Cat $ZED_FILE".into(),
            command: "cat".into(),
            args: vec!["$ZED_FILE".into(), "-n".into()],
            ..Default::default()
        };
        let r = resolve(&d, &v).unwrap();
        assert_eq!(r.cwd.as_deref(), Some(Path::new("/p")));
        assert_eq!(command_line(&r, false), "cat '/p/it'\\''s here.txt' -n");
        assert_eq!(command_line(&r, true), "cat '/p/it''s here.txt' -n");
        let a = argv(&r, false);
        assert_eq!(a[1], "-c");
        let mut with_shell = r.clone();
        with_shell.shell = Some(vec!["pwsh".into()]);
        assert_eq!(argv(&with_shell, true)[1], "-Command");
        with_shell.shell = Some(vec!["bash".into(), "-lc".into()]);
        assert_eq!(argv(&with_shell, false)[..2], ["bash", "-lc"]);
    }

    #[test]
    fn one_off_tasks_and_the_web_app() {
        let v = vars(&[("ZED_FILE", "/p/a.js"), ("ZED_FILENAME", "a.js")]);
        let mut r = resolve(&one_off_def("echo $ZED_FILENAME"), &v).unwrap();
        assert_eq!(r.label, "echo a.js");
        assert_eq!(r.command, "echo a.js");
        r.one_off = Some("echo $ZED_FILENAME".into());
        // the web app: a one-off command is JavaScript, shown with its value
        let none = |_: &str| None;
        let (code, _, echo) = script_of(&r, none).unwrap();
        assert_eq!(code, "echo $ZED_FILENAME");
        assert!(echo);
        // node on an open document runs its text
        let open = |f: &str| (f == "/p/a.js").then(|| ("1 + 1".to_string(), "a.js".to_string()));
        let node = resolve(
            &TaskDef {
                label: "Run".into(),
                command: "node".into(),
                args: vec!["--trace-warnings".into(), "$ZED_FILE".into()],
                ..Default::default()
            },
            &v,
        )
        .unwrap();
        assert_eq!(
            script_of(&node, open),
            Some(("1 + 1".into(), "a.js".into(), false))
        );
        let mut deno = node.clone();
        deno.command = "/usr/bin/deno run".into();
        assert!(script_of(&deno, open).is_some());
        // other programs do not run in the browser, nor files not open
        let mut cargo = node.clone();
        cargo.command = "cargo".into();
        assert!(script_of(&cargo, open).is_none());
        assert!(script_of(&node, none).is_none());
    }

    #[test]
    fn rust_packages_and_module_paths() {
        assert_eq!(
            cargo_package("[workspace]\n[package]\nname = \"nex-core\"\nversion = \"1\"\n")
                .as_deref(),
            Some("nex-core")
        );
        assert_eq!(cargo_package("[workspace]\nmembers = []\n"), None);
        assert_eq!(rust_module_path(Path::new("src/lib.rs")), "");
        assert_eq!(rust_module_path(Path::new("src/a/b.rs")), "a::b");
        assert_eq!(rust_module_path(Path::new("src/a/mod.rs")), "a");
        assert_eq!(rust_module_path(Path::new("tests/it.rs")), "");
        assert_eq!(
            rust_bin(Path::new("src/bin/tool.rs")).as_deref(),
            Some("--bin tool")
        );
        assert_eq!(rust_bin(Path::new("src/main.rs")), None);
    }

    #[test]
    fn language_tasks_resolve_for_a_runnable() {
        let mut v = vars(&[
            ("ZED_FILE", "/p/src/a.rs"),
            ("ZED_DIRNAME", "/p/src"),
            ("ZED_CUSTOM_RUST_PACKAGE", "demo"),
            ("ZED_CUSTOM_RUST_MANIFEST_DIRNAME", "/p"),
            ("ZED_CUSTOM_RUST_MODULE_PATH", "a"),
        ]);
        let r = nex_syntax::Runnable {
            tags: vec!["rust-test".into()],
            run: 0..1,
            symbol: "adds".into(),
            captures: Default::default(),
        };
        runnable_context(&r, &mut v);
        let test = language_tasks("rust")
            .into_iter()
            .find(|d| d.tags.contains(&"rust-test".to_string()))
            .unwrap();
        let t = resolve(&test, &v).unwrap();
        assert_eq!(t.label, "Test 'adds' (package: demo)");
        assert_eq!(t.args.last().unwrap(), "a::adds");
        assert_eq!(t.cwd.as_deref(), Some(Path::new("/p")));
        // the JavaScript runner of package.json
        assert_eq!(
            js_test_runner("{\"devDependencies\": {\"vitest\": \"1\"}}"),
            "vitest"
        );
        assert_eq!(js_test_runner("{}"), "node");
    }
}
