//! Runs the tests: the commands for what was chosen, a thread that runs
//! them and reads what they say, and what the debugger is to start for a
//! test.

use super::coverage::{self, FileCoverage, Format};
use super::model::{title_pattern, Case, CaseId, Framework, Project};
use super::place::{Place, Remote};
use super::report::{self, Report};
use crate::remote::sh;
use nex_ext_host::dap::AdapterStart;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

/// Vitest's packages for coverage.
const JS_COVERAGE: &[&str] = &["@vitest/coverage-v8", "@vitest/coverage-istanbul"];

/// Something missing, and the command that puts it right.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub text: String,
    /// The button's text and the command it runs in a terminal.
    pub fix: Option<(String, String)>,
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Problem { text, fix: None }
    }
}

/// What a test run tells the panel.
pub enum Event {
    /// A line of output.
    Line(String),
    Report(Report),
    Coverage(HashMap<PathBuf, FileCoverage>),
    /// The debugger is to start this.
    Debug(Box<nex_ext_host::dap::SessionStart>),
    /// The run ended, with why it did not work.
    Done(Option<Problem>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Cargo,
    Go,
    /// The JSON file at the end.
    Javascript,
    /// The file our plugin writes while it runs.
    Pytest,
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    reads: Reads,
    /// Prepares or gathers coverage: shown only when it goes wrong.
    quiet: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub coverage: Option<(Format, String)>,
}

/// The programs and folders a plan is made with.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// The Python of the project.
    pub python: String,
    /// A folder of the run's own, for the reports: on the server, for a
    /// project there.
    pub scratch: PathBuf,
    /// Where NotepadEX keeps the debug adapters it downloads.
    pub install: Option<PathBuf>,
    /// The variables of the project's toolchains (crate::toolchains).
    pub env: Vec<(String, String)>,
    /// What was found on the server of a remote project.
    there: Option<There>,
}

impl Tools {
    pub fn new(python: String, install: Option<PathBuf>) -> Tools {
        Tools {
            python,
            scratch: scratch_dir(),
            install,
            env: Vec::new(),
            there: None,
        }
    }

    fn scratch(&self, name: &str) -> String {
        match &self.there {
            Some(t) => format!("{}/{name}", t.scratch),
            None => self.scratch.join(name).display().to_string(),
        }
    }

    /// The program `cargo`, `node`...: the server's PATH has its own.
    fn program(&self, name: &str) -> String {
        match &self.there {
            Some(_) => name.to_string(),
            None => crate::toolchains::which(name, &self.env)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| name.to_string()),
        }
    }

    /// The most characters of names on a command line.
    fn max_line(&self) -> usize {
        // the names are quoted for the shells on the way
        match &self.there {
            Some(_) => MAX_LINE / 3,
            None => MAX_LINE,
        }
    }
}

/// What a server has for the tests of a project.
#[derive(Debug, Clone, Default, PartialEq)]
struct There {
    /// A folder of the run's own.
    scratch: String,
    /// The project's folder with its links followed.
    real: String,
    python: String,
    /// The script of Jest or Vitest, when it is installed.
    js_tool: Option<String>,
    /// Vitest's coverage package is installed.
    js_coverage: bool,
}

/// Longer command lines than this are split (Windows allows 32,767
/// characters).
const MAX_LINE: usize = 24_000;

fn chunks(names: Vec<String>, max: usize) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut size = max;
    for n in names {
        size += n.len() + 3;
        if size > max {
            out.push(Vec::new());
            size = n.len();
        }
        if let Some(last) = out.last_mut() {
            last.push(n);
        }
    }
    out
}

/// `cargo test`'s options for the target a container is.
fn cargo_target_args(project: &Project, container: &str) -> Vec<String> {
    let mut out = Vec::new();
    if container == "doc" {
        out.push("--doc".to_string());
    } else if container == "src" {
        if project.lib {
            out.push("--lib".to_string());
        }
        if project.bins {
            out.push("--bins".to_string());
        }
    } else {
        // tests/api.rs, tests/api/main.rs, src/bin/tool.rs
        let name = container
            .trim_end_matches("/main.rs")
            .trim_end_matches(".rs")
            .rsplit('/')
            .next()
            .unwrap_or("");
        let kind = match container.split('/').next() {
            Some("tests") => "--test",
            Some("examples") => "--example",
            Some("benches") => "--bench",
            _ => "--bin",
        };
        out.extend([kind.to_string(), name.to_string()]);
    }
    out
}

/// The selection by container: the names asked for in each, none for all
/// of it.
fn by_container(selection: &[CaseId]) -> BTreeMap<&str, Vec<&CaseId>> {
    let mut out: BTreeMap<&str, Vec<&CaseId>> = BTreeMap::new();
    for s in selection {
        out.entry(&s.container).or_default().push(s);
    }
    for ids in out.values_mut() {
        if ids.iter().any(|i| i.path.is_empty()) {
            ids.clear();
        }
    }
    out
}

fn cargo_args(
    project: &Project,
    container: &str,
    ids: &[&CaseId],
    tools: &Tools,
) -> Vec<Vec<String>> {
    let target = cargo_target_args(project, container);
    if ids.is_empty() {
        return vec![target];
    }
    let cases: Vec<&Case> = ids.iter().flat_map(|id| project.tests_in(id)).collect();
    let ignored = !cases.is_empty() && cases.iter().all(|c| c.ignored);
    // the cases of an rstest are only known once they ran: its name is
    // then a part of theirs. rustdoc's own names are not what it prints.
    let exact = container != "doc" && !cases.iter().any(|c| c.many);
    let mut names: Vec<String> = cases
        .iter()
        .map(|c| match c.id.container.as_str() {
            "doc" => c.id.path.concat(),
            _ => c.id.path.join("::"),
        })
        .collect();
    names.sort();
    names.dedup();
    chunks(names, tools.max_line())
        .into_iter()
        .map(|names| {
            let mut args = target.clone();
            args.push("--".into());
            if exact {
                args.push("--exact".into());
            }
            if ignored {
                args.push("--include-ignored".into());
            }
            args.extend(names);
            args
        })
        .collect()
}

/// The names of JavaScript tests as a pattern for `-t`.
fn js_pattern(project: &Project, ids: &[&CaseId]) -> Option<String> {
    // Vitest 5 puts ` > ` between the titles, older ones a space
    let between = match project.framework {
        Framework::Vitest => "( > | )",
        _ => " ",
    };
    let mut parts = Vec::new();
    for id in ids {
        let case = project.case(id);
        let group = case.is_none_or(|c| c.group);
        let titles: Vec<String> = match case.and_then(|c| c.reported.as_ref()) {
            Some(r) => r.iter().map(|t| title_pattern_exact(t)).collect(),
            None => id.path.iter().map(|t| title_pattern(t)).collect(),
        };
        let name = titles.join(between);
        parts.push(if group {
            format!("{name}{between}")
        } else {
            format!("{name}$")
        });
    }
    let pattern = format!("^({})", parts.join("|"));
    (!parts.is_empty() && pattern.len() < 8_000).then_some(pattern)
}

/// A title as it is, for a regular expression.
fn title_pattern_exact(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let special = "\\^$.|?*+()[]{}/".contains(c);
            special.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// `node_modules/<path>` in the project's folder or one above it.
fn node_module(dir: &Path, path: &str) -> Option<PathBuf> {
    dir.ancestors()
        .map(|d| d.join("node_modules").join(path))
        .find(|p| p.exists())
}

/// The package of a JavaScript tool, and its script in it.
fn js_module(framework: Framework) -> (&'static str, &'static str) {
    match framework {
        Framework::Vitest => ("vitest", "vitest/vitest.mjs"),
        _ => ("jest", "jest/bin/jest.js"),
    }
}

fn js_tool(project: &Project, tools: &Tools) -> Result<String, Problem> {
    let (module, file) = js_module(project.framework);
    let found = match &tools.there {
        Some(t) => t.js_tool.clone(),
        None => node_module(&project.dir, file).map(|p| p.display().to_string()),
    };
    found.ok_or_else(|| Problem {
        text: format!(
            "{module} is not installed in {}.",
            crate::remote::shown(&project.dir)
        ),
        fix: Some(("Install Packages".into(), "npm install".into())),
    })
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// What to run for `selection` (everything when empty).
pub fn plan(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
) -> Result<Plan, Problem> {
    let mut steps = Vec::new();
    let mut coverage = None;
    let scratch = |name: &str| tools.scratch(name);
    match project.framework {
        Framework::Cargo => {
            let mut runs = Vec::new();
            for (container, ids) in by_container(selection) {
                if container != "doc" || !covered {
                    runs.extend(cargo_args(project, container, &ids, tools));
                }
            }
            if selection.is_empty() {
                runs.push(Vec::new());
            }
            let step = |args: Vec<String>, reads: Reads| Step {
                program: tools.program("cargo"),
                args,
                env: vec![("CARGO_TERM_COLOR".into(), "never".into())],
                reads,
                quiet: reads == Reads::Nothing,
            };
            if covered {
                let args = strings(&["llvm-cov", "clean", "--profraw-only"]);
                steps.push(step(args, Reads::Nothing));
            }
            for run in runs {
                let mut args = if covered {
                    strings(&["llvm-cov", "--no-report", "--no-fail-fast"])
                } else {
                    strings(&["test", "--no-fail-fast"])
                };
                args.extend(run);
                steps.push(step(args, Reads::Cargo));
            }
            // stable Rust measures no doc tests, but they still are run
            let docs = |c: &str| c == "doc";
            let known = project.cases.iter().any(|c| docs(&c.id.container));
            if covered
                && known
                && (selection.is_empty() || selection.iter().any(|s| docs(&s.container)))
            {
                let ids = by_container(selection).remove("doc").unwrap_or_default();
                for run in cargo_args(project, "doc", &ids, tools) {
                    let mut args = strings(&["test", "--no-fail-fast"]);
                    args.extend(run);
                    steps.push(step(args, Reads::Cargo));
                }
            }
            if covered {
                let out = scratch("lcov.info");
                let mut args = strings(&["llvm-cov", "report", "--lcov", "--output-path"]);
                args.push(out.clone());
                steps.push(step(args, Reads::Nothing));
                coverage = Some((Format::Lcov, out));
            }
        }
        Framework::Go => {
            let mut args = strings(&["test", "-json"]);
            if covered {
                let out = scratch("cover.out");
                args.push(format!("-coverprofile={out}"));
                args.push("-coverpkg=./...".into());
                coverage = Some((Format::GoProfile, out));
            }
            let chosen = by_container(selection);
            if let Some(run) = go_pattern(&chosen) {
                args.extend(["-run".into(), run]);
            }
            if chosen.is_empty() {
                args.push("./...".into());
            }
            args.extend(chosen.keys().map(|c| match *c {
                "." => ".".to_string(),
                c => format!("./{c}"),
            }));
            steps.push(Step {
                program: tools.program("go"),
                args,
                env: Vec::new(),
                reads: Reads::Go,
                quiet: false,
            });
        }
        Framework::Pytest => {
            let mut ids = Vec::new();
            for (container, chosen) in by_container(selection) {
                if chosen.is_empty() {
                    ids.push(container.to_string());
                }
                ids.extend(chosen.iter().map(|id| pytest_id(id)));
            }
            let runs = if ids.is_empty() {
                vec![Vec::new()]
            } else {
                chunks(ids, tools.max_line())
            };
            let plugin = scratch("plugin");
            // the server's own is added there
            let own = match &tools.there {
                Some(_) => Default::default(),
                None => std::env::var_os("PYTHONPATH").unwrap_or_default(),
            };
            let path = match own.is_empty() {
                true => plugin,
                false => {
                    let all = std::iter::once(PathBuf::from(&plugin));
                    let all = std::env::join_paths(all.chain(std::env::split_paths(&own)));
                    all.map_or(plugin, |p| p.to_string_lossy().into_owned())
                }
            };
            let mut env = vec![
                ("PYTHONPATH".to_string(), path),
                ("NOTEPADEX_TEST_REPORT".into(), scratch("report.jsonl")),
                ("PYTHONIOENCODING".into(), "utf-8".into()),
            ];
            if covered {
                env.push(("COVERAGE_FILE".into(), scratch("coverage.db")));
            }
            for (i, run) in runs.into_iter().enumerate() {
                let mut args = Vec::new();
                if covered {
                    args.extend(strings(&["-m", "coverage", "run", "--source=."]));
                    if i > 0 {
                        args.push("--append".into());
                    }
                }
                args.extend(strings(&[
                    "-m",
                    "pytest",
                    "-p",
                    "notepadex_pytest_plugin",
                    "--color=no",
                ]));
                args.extend(run);
                steps.push(Step {
                    program: tools.python.clone(),
                    args,
                    env: env.clone(),
                    reads: Reads::Pytest,
                    quiet: false,
                });
            }
            if covered {
                let out = scratch("coverage.json");
                let mut args = strings(&["-m", "coverage", "json", "-o"]);
                args.push(out.clone());
                steps.push(Step {
                    program: tools.python.clone(),
                    args,
                    env,
                    reads: Reads::Nothing,
                    quiet: true,
                });
                coverage = Some((Format::CoveragePy, out));
            }
        }
        Framework::Jest | Framework::Vitest => {
            let vitest = project.framework == Framework::Vitest;
            let mut args = vec![js_tool(project, tools)?];
            args.extend(js_args(project, selection));
            let out = scratch("report.json");
            if vitest {
                args.extend(strings(&["--reporter=default", "--reporter=json"]));
                args.push(format!("--outputFile.json={out}"));
            } else {
                args.push("--json".into());
                args.push(format!("--outputFile={out}"));
            }
            if covered {
                let dir = scratch("coverage");
                if vitest {
                    let installed = match &tools.there {
                        Some(t) => t.js_coverage,
                        None => JS_COVERAGE
                            .iter()
                            .any(|m| node_module(&project.dir, m).is_some()),
                    };
                    if !installed {
                        return Err(Problem {
                            text: "Vitest needs the package @vitest/coverage-v8 for coverage."
                                .into(),
                            fix: Some((
                                "Install It".into(),
                                "npm install --save-dev @vitest/coverage-v8".into(),
                            )),
                        });
                    }
                    args.extend(strings(&[
                        "--coverage.enabled",
                        "--coverage.reporter=lcovonly",
                        "--coverage.reportOnFailure",
                    ]));
                    args.push(format!("--coverage.reportsDirectory={dir}"));
                } else {
                    args.extend(strings(&["--coverage", "--coverageReporters=lcovonly"]));
                    args.push(format!("--coverageDirectory={dir}"));
                }
                coverage = Some((Format::Lcov, format!("{dir}/lcov.info")));
            }
            steps.push(Step {
                program: tools.program("node"),
                args,
                env: vec![("NO_COLOR".into(), "1".into())],
                reads: Reads::Javascript,
                quiet: false,
            });
        }
    }
    Ok(Plan { steps, coverage })
}

/// The files and names of a selection for Jest or Vitest.
fn js_args(project: &Project, selection: &[CaseId]) -> Vec<String> {
    let vitest = project.framework == Framework::Vitest;
    let mut args = Vec::new();
    if vitest {
        args.push("run".into());
    }
    let chosen = by_container(selection);
    // a name for one file and all of another: the names are left out
    if !chosen.is_empty() && chosen.values().all(|ids| !ids.is_empty()) {
        let ids: Vec<&CaseId> = chosen.values().flatten().copied().collect();
        if let Some(p) = js_pattern(project, &ids) {
            args.extend(["-t".to_string(), p]);
        }
    }
    if !chosen.is_empty() && !vitest {
        args.push("--runTestsByPath".into());
    }
    args.extend(chosen.keys().map(|c| c.to_string()));
    args
}

fn pytest_id(id: &CaseId) -> String {
    format!("{}::{}", id.container, Framework::Pytest.join(&id.path))
}

/// `-run` for a selection in Go: the tests by name, or one subtest.
fn go_pattern(chosen: &BTreeMap<&str, Vec<&CaseId>>) -> Option<String> {
    if chosen.is_empty() || chosen.values().any(|ids| ids.is_empty()) {
        return None;
    }
    let ids: Vec<&CaseId> = chosen.values().flatten().copied().collect();
    if let [one] = ids.as_slice() {
        let parts: Vec<String> = one
            .path
            .iter()
            .map(|p| format!("^{}$", title_pattern_exact(p).replace("\\/", "/")))
            .collect();
        return Some(parts.join("/"));
    }
    let mut names: Vec<&str> = ids.iter().map(|id| id.path[0].as_str()).collect();
    names.sort();
    names.dedup();
    Some(format!("^({})$", names.join("|")))
}

// ---- running -------------------------------------------------------------------

/// What an output line says is missing, with the command that installs it.
fn missing(line: &str, python: &str, there: bool) -> Option<Problem> {
    let windows = cfg!(windows) && !there;
    let python = if python.contains(' ') {
        if windows {
            format!("& '{python}'")
        } else {
            format!("'{python}'")
        }
    } else {
        python.to_string()
    };
    let fix = |text: &str, label: &str, command: String| {
        Some(Problem {
            text: text.into(),
            fix: Some((label.into(), command)),
        })
    };
    if line.contains("no such command: `llvm-cov`") {
        return fix(
            "Coverage of Rust tests needs cargo-llvm-cov.",
            "Install cargo-llvm-cov",
            if windows {
                "rustup component add llvm-tools; cargo install cargo-llvm-cov --locked".into()
            } else {
                "rustup component add llvm-tools && cargo install cargo-llvm-cov --locked".into()
            },
        );
    }
    if line.contains("failed to find llvm-tools") {
        return fix(
            "cargo-llvm-cov needs Rust's llvm-tools.",
            "Install llvm-tools",
            "rustup component add llvm-tools".into(),
        );
    }
    for (module, what) in [
        ("pytest", "to run the tests"),
        ("coverage", "for coverage"),
        ("debugpy", "to debug"),
    ] {
        if line.ends_with(&format!("No module named {module}"))
            || line.ends_with(&format!("No module named '{module}'"))
        {
            return fix(
                &format!("The project's Python has no {module}, which is needed {what}."),
                &format!("Install {module}"),
                format!("{python} -m pip install {module}"),
            );
        }
    }
    None
}

/// Runs a command, its output and errors together, line by line, until
/// it ends or `stop` is set. `tick` is called ten times a second and once
/// at the end.
fn run_step(
    step: &Step,
    dir: &Path,
    stop: &AtomicBool,
    mut line: impl FnMut(String),
    mut tick: impl FnMut(),
) -> Result<bool, String> {
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&step.program);
    cmd.args(&step.args)
        .envs(step.env.iter().map(|(k, v)| (k, v)))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(writer.try_clone().map_err(|e| e.to_string())?)
        .stderr(writer);
    nex_lsp::install::hide_console(&mut cmd);
    let mut tree = nex_lsp::process::Tree::spawn(&mut cmd)
        .map_err(|e| format!("{} did not start: {e}", step.program))?;
    // this process's ends of the pipe, or it never closes
    drop(cmd);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(reader);
        let mut buf = Vec::new();
        while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                return;
            }
            buf.clear();
        }
    });
    let mut ended = None;
    loop {
        if stop.load(Ordering::Relaxed) {
            tree.kill();
            return Err("Stopped".into());
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => {
                line(l);
                // what is there already, before the report is looked at
                for l in rx.try_iter().take(500) {
                    line(l);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                // something it started may keep the pipe open
                if ended.is_some() {
                    break;
                }
                ended = tree.try_wait().ok().flatten();
            }
        }
        tick();
    }
    let status = match ended {
        Some(s) => s,
        None => tree.child().wait().map_err(|e| e.to_string())?,
    };
    tick();
    Ok(status.success())
}

// ---- running on a server ------------------------------------------------------------

/// Stands before the whole report at the end of what a step's error
/// output says.
const REPORT_MARK: &str = "=== NotepadEX: report ===";

/// Makes the run's folder on the server, with our pytest plugin in it, and
/// looks for what the project needs there, in one connection.
fn prepare_there(project: &Project, remote: &Remote) -> Result<There, Problem> {
    let find_up = |tests: &str| {
        format!("e=$PWD; while :; do {tests}; [ \"$e\" = / ] && break; e=$(dirname \"$e\"); done")
    };
    let look = match project.framework {
        Framework::Pytest => format!(
            "p=; {}; [ -n \"$p\" ] || p=$(command -v python3 || command -v python); \
             printf '\\nNEX:python=%s\\n' \"${{p:-python3}}\"",
            find_up(
                "for v in .venv venv; do [ -z \"$p\" ] && [ -x \"$e/$v/bin/python\" ] && p=$e/$v/bin/python; done"
            )
        ),
        Framework::Jest | Framework::Vitest => {
            let (_, script) = js_module(project.framework);
            let coverage: Vec<String> = JS_COVERAGE
                .iter()
                .map(|m| format!("[ -d \"$e/node_modules/{m}\" ] && c=1"))
                .collect();
            format!(
                "p=; c=; {}; printf '\\nNEX:js=%s\\nNEX:cover=%s\\n' \"$p\" \"$c\"",
                find_up(&format!(
                    "[ -z \"$p\" ] && [ -f \"$e/node_modules/{script}\" ] && p=$e/node_modules/{script}; {}",
                    coverage.join("; ")
                ))
            )
        }
        Framework::Cargo | Framework::Go => ":".to_string(),
    };
    let script = format!(
        "cd -- {} || exit 1; d=$(mktemp -d \"${{TMPDIR:-/tmp}}/notepadex-tests.XXXXXX\") || exit 1; \
         mkdir \"$d/plugin\" && cat > \"$d/plugin/notepadex_pytest_plugin.py\" || exit 1; \
         printf '\\nNEX:scratch=%s\\nNEX:real=%s\\n' \"$d\" \"$(pwd -P)\"; {look}; exit 0",
        nex_core::ssh::quote(&remote.dir)
    );
    let out = nex_core::ssh::run_input(
        &remote.server,
        &nex_core::ssh::login_shell(&remote.server, &sh(&script)),
        Some(include_bytes!("pytest_plugin.py")),
    )
    .map_err(|e| format!("{}: {e}", remote.server))?;
    let value = |key: &str| {
        out.lines()
            .filter_map(|l| l.strip_prefix("NEX:")?.strip_prefix(key)?.strip_prefix('='))
            .find(|v| !v.is_empty())
            .map(str::to_string)
    };
    Ok(There {
        scratch: value("scratch").ok_or_else(|| {
            format!(
                "{}: no folder for the reports could be made.",
                remote.server
            )
        })?,
        real: value("real").unwrap_or_else(|| remote.dir.clone()),
        python: value("python").unwrap_or_default(),
        js_tool: value("js"),
        js_coverage: value("cover").is_some(),
    })
}

/// What runs on the server for a step. Its output and errors come on the
/// standard output; the error output has pytest's reports as they are
/// written and, after [`REPORT_MARK`], the whole report. Nothing is ever
/// sent on the input: when it closes (Stop, or the connection is gone),
/// everything the step started is ended.
fn step_script(step: &Step, dir: &str, scratch: &str) -> String {
    use nex_core::ssh::quote;
    let mut s = format!("cd -- {} || exit 1; ", quote(dir));
    for (k, v) in &step.env {
        s.push_str(&format!("export {k}={}", quote(v)));
        if k == "PYTHONPATH" {
            s.push_str("\"${PYTHONPATH:+:$PYTHONPATH}\"");
        }
        s.push_str("; ");
    }
    // the shell is the first process of its group: sshd and Docker see to
    // that
    s.push_str(
        "exec 3<&0 </dev/null; \
         { trap '' TERM HUP; while read -r _ <&3; do :; done; kill -TERM -$$; sleep 2; kill -KILL -$$; } >/dev/null 2>&1 & \
         w=$!; exec 3<&-; ",
    );
    let report = match step.reads {
        Reads::Pytest => Some(format!("{scratch}/report.jsonl")),
        Reads::Javascript => Some(format!("{scratch}/report.json")),
        _ => None,
    };
    let follow = report.as_ref().filter(|_| step.reads == Reads::Pytest);
    if let Some(f) = follow {
        // the steps before this one wrote there too
        s.push_str(&format!(
            ": > {0}; tail -f {0} >&2 2>/dev/null & t=$!; ",
            quote(f)
        ));
    }
    let words: Vec<String> = std::iter::once(&step.program)
        .chain(&step.args)
        .map(|a| quote(a))
        .collect();
    s.push_str(&format!("{} 2>&1; s=$?; ", words.join(" ")));
    if follow.is_some() {
        s.push_str("kill $t 2>/dev/null; wait $t 2>/dev/null; ");
    }
    if let Some(f) = &report {
        s.push_str(&format!(
            "printf '\\n%s\\n' {} >&2; cat {} >&2; ",
            quote(REPORT_MARK),
            quote(f)
        ));
    }
    s.push_str("kill -KILL $w 2>/dev/null; exit $s");
    s
}

/// [`run_step`] for a project on a server. `report` is given each line of
/// pytest's reports; the report of a JavaScript tool is the result's
/// second part.
fn run_step_there(
    step: &Step,
    remote: &Remote,
    there: &There,
    stop: &AtomicBool,
    mut line: impl FnMut(String),
    mut report: impl FnMut(&str),
) -> Result<(bool, String), String> {
    let script = step_script(step, &remote.dir, &there.scratch);
    let script = nex_core::ssh::login_shell(&remote.server, &sh(&script));
    let mut cmd = nex_core::ssh::command(&remote.server, &script);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree =
        nex_lsp::process::Tree::spawn(&mut cmd).map_err(|e| format!("{}: {e}", remote.server))?;
    let input = tree.child().stdin.take();
    let (tx, rx) = channel();
    let mut readers: Vec<(bool, Box<dyn std::io::Read + Send>)> = Vec::new();
    if let Some(out) = tree.child().stdout.take() {
        readers.push((false, Box::new(out)));
    }
    if let Some(err) = tree.child().stderr.take() {
        readers.push((true, Box::new(err)));
    }
    for (errors, from) in readers {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(from);
            let mut buf = Vec::new();
            while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                let l = String::from_utf8_lossy(&buf).into_owned();
                if tx.send((errors, l)).is_err() {
                    return;
                }
                buf.clear();
            }
        });
    }
    drop(tx);
    let mut whole: Option<String> = None;
    let mut told = 0;
    let is_json = |l: &str| serde_json::from_str::<serde::de::IgnoredAny>(l).is_ok();
    loop {
        if stop.load(Ordering::Relaxed) {
            // the server ends what runs there
            drop(input);
            let until = std::time::Instant::now() + Duration::from_secs(4);
            while std::time::Instant::now() < until && matches!(tree.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
            tree.kill();
            return Err("Stopped".into());
        }
        let (errors, l) = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if !errors {
            line(l);
        } else if let Some(w) = &mut whole {
            w.push_str(&l);
        } else if l.trim_end() == REPORT_MARK {
            whole = Some(String::new());
        } else if step.reads == Reads::Pytest && l.starts_with('{') {
            // the last may be cut short: it is in the whole report
            if is_json(&l) {
                told += 1;
                report(&l);
            }
        } else if !l.trim().is_empty() {
            // what ssh itself says
            line(l);
        }
    }
    let whole = whole.unwrap_or_default();
    if step.reads == Reads::Pytest {
        whole.lines().skip(told).for_each(&mut report);
    }
    let status = tree.child().wait().map_err(|e| e.to_string())?;
    Ok((status.success(), whole))
}

/// The run's folder on the server, removed after it.
struct ScratchThere(nex_core::ssh::Server, String);

impl Drop for ScratchThere {
    fn drop(&mut self) {
        let (server, dir) = (self.0.clone(), self.1.clone());
        std::thread::spawn(move || {
            let script = format!("rm -rf -- {}", nex_core::ssh::quote(&dir));
            let _ = nex_core::ssh::run(&server, &script);
        });
    }
}

/// A scratch folder of its own for each run, removed after it.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn scratch_dir() -> PathBuf {
    use std::sync::atomic::AtomicU32;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("notepadex-tests-{}-{n}", std::process::id()))
}

/// Runs the tests of `selection` (all when empty) and tells `tx` about
/// them; the last event is [`Event::Done`].
pub fn run(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) {
    let result = run_all(project, selection, covered, tools, stop, tell);
    tell(Event::Done(result.err()));
}

fn prepare(tools: &Tools) -> Result<Scratch, Problem> {
    let plugin = tools.scratch.join("plugin");
    std::fs::create_dir_all(&plugin).map_err(|e| format!("{}: {e}", plugin.display()))?;
    let scratch = Scratch(tools.scratch.clone());
    std::fs::write(
        plugin.join("notepadex_pytest_plugin.py"),
        include_str!("pytest_plugin.py"),
    )
    .map_err(|e| e.to_string())?;
    Ok(scratch)
}

fn shown_command(step: &Step) -> String {
    let program = Path::new(&step.program)
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let quoted: Vec<String> = step
        .args
        .iter()
        .map(|a| crate::tasks::quote_posix(a))
        .collect();
    let mut line = format!("> {program} {}", quoted.join(" "));
    if line.chars().count() > 600 {
        line = line.chars().take(600).chain(['\u{2026}']).collect();
    }
    line
}

fn run_all(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<(), Problem> {
    let mut tools = tools.clone();
    let mut _scratch = (None, None);
    let place = match &project.remote {
        Some(r) => {
            let there = prepare_there(project, r)?;
            _scratch.0 = Some(ScratchThere(r.server.clone(), there.scratch.clone()));
            let place = Place::remote(&project.dir, r, &there.real);
            tools.python = there.python.clone();
            tools.there = Some(there);
            place
        }
        None => {
            _scratch.1 = Some(prepare(&tools)?);
            Place::local(&project.dir)
        }
    };
    let tools = &tools;
    let mut plan = plan(project, selection, covered, tools)?;
    if tools.there.is_none() {
        for step in &mut plan.steps {
            // a step's own variables come first
            let own = std::mem::replace(&mut step.env, tools.env.clone());
            nex_lsp::toolchain::set_vars(&mut step.env, own);
        }
    }
    let report_file = tools.scratch.join("report.jsonl");
    let mut read = 0; // how much of the plugin's file was taken in
    let mut any = false;
    let mut problem = None;
    let mut failed = false;
    for step in &plan.steps {
        if !step.quiet {
            tell(Event::Line(shown_command(step)));
        }
        let mut cargo = report::Cargo::new(&place);
        let mut go = report::Go::new(&place, &project.module);
        let mut kept = Vec::new();
        let reported = std::cell::Cell::new(false);
        let mut line = |raw: String| {
            let mut text = Some(report::plain(&raw));
            let mut reports = Vec::new();
            match step.reads {
                Reads::Cargo => reports = cargo.line(text.as_deref().unwrap_or("")),
                Reads::Go => (text, reports) = go.line(raw.trim_end_matches(['\r', '\n'])),
                _ => {}
            }
            for r in reports {
                reported.set(true);
                tell(Event::Report(r));
            }
            if let Some(t) = text {
                if problem.is_none() {
                    problem = missing(&t, &tools.python, project.remote.is_some());
                }
                if step.quiet {
                    kept.push(t);
                } else {
                    tell(Event::Line(t));
                }
            }
        };
        let on_report = |l: &str| {
            if let Some(r) = report::pytest(l, &place) {
                reported.set(true);
                tell(Event::Report(r));
            }
        };
        let (ok, whole) = match (&project.remote, &tools.there) {
            (Some(remote), Some(there)) => {
                run_step_there(step, remote, there, stop, &mut line, on_report)?
            }
            _ => {
                let tick = || {
                    if step.reads != Reads::Pytest {
                        return;
                    }
                    let bytes = std::fs::read(&report_file).unwrap_or_default();
                    // whole lines only: the last may still be written
                    let new = bytes.get(read..).unwrap_or_default();
                    let Some(end) = new.iter().rposition(|b| *b == b'\n') else {
                        return;
                    };
                    let new = &new[..=end];
                    read += new.len();
                    String::from_utf8_lossy(new).lines().for_each(on_report);
                };
                let ok = run_step(step, &project.dir, stop, &mut line, tick)?;
                let whole = match step.reads {
                    Reads::Javascript => std::fs::read_to_string(tools.scratch.join("report.json")),
                    _ => Ok(String::new()),
                };
                (ok, whole.unwrap_or_default())
            }
        };
        for r in cargo.end() {
            tell(Event::Report(r));
        }
        if step.reads == Reads::Javascript {
            for r in report::javascript(&whole, &place) {
                reported.set(true);
                tell(Event::Report(r));
            }
        }
        any |= reported.get();
        if let Some(p) = problem {
            return Err(p);
        }
        if step.quiet && !ok {
            for l in kept {
                tell(Event::Line(l));
            }
            return Err(format!("{} failed: see the log.", shown_command(step)).into());
        }
        failed |= !ok && !reported.get();
    }
    if let Some((format, file)) = &plan.coverage {
        let text = match &project.remote {
            Some(r) => {
                let script = format!("cat -- {}", nex_core::ssh::quote(file));
                nex_core::ssh::run(&r.server, &script)
            }
            None => std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}")),
        };
        if any || text.is_ok() {
            let found = text
                .and_then(|t| coverage::load(*format, &t, &place, &project.module))
                .map_err(|e| format!("No coverage was written ({e})."))?;
            tell(Event::Coverage(found));
        }
    }
    if failed && !any {
        return Err(Problem::from(
            "The tests did not run: see the log.".to_string(),
        ));
    }
    if !any {
        return Err(Problem::from("No test ran.".to_string()));
    }
    Ok(())
}

// ---- debugging -------------------------------------------------------------------

const JS_DEBUG: nex_lsp::servers::Download = nex_lsp::servers::Download {
    repo: "microsoft/vscode-js-debug",
    assets: &[("any", "js-debug-dap-v*.tar.gz")],
    bin: "dapDebugServer.js",
    java: None,
};

const CODELLDB: nex_lsp::servers::Download = nex_lsp::servers::Download {
    repo: "vadimcn/codelldb",
    assets: &[
        ("linux-x64", "codelldb-linux-x64.vsix"),
        ("linux-arm64", "codelldb-linux-arm64.vsix"),
        ("macos-x64", "codelldb-darwin-x64.vsix"),
        ("macos-arm64", "codelldb-darwin-arm64.vsix"),
        ("windows-x64", "codelldb-win32-x64.vsix"),
    ],
    bin: "codelldb",
    java: None,
};

/// Where a test is debugged: on this computer, or where its project is.
struct Side<'a> {
    tools: &'a Tools,
    remote: Option<&'a Remote>,
    dir: PathBuf,
}

impl Side<'_> {
    /// The project's folder, as the tools there name it.
    fn dir(&self) -> String {
        match self.remote {
            Some(r) => r.dir.clone(),
            None => self.dir.display().to_string(),
        }
    }

    /// `rel` of the project (with `/`).
    fn join(&self, rel: &str) -> String {
        match self.remote {
            Some(_) if rel == "." => self.dir(),
            Some(r) => crate::sftp::proto::join(&r.dir, rel),
            None => self.dir.join(rel).display().to_string(),
        }
    }

    fn which(&self, name: &str) -> Option<String> {
        match self.remote {
            Some(r) => nex_core::ssh::which(&r.server, name),
            None => nex_lsp::install::which(name, None, "").map(|p| p.display().to_string()),
        }
    }

    fn free_port(&self) -> Result<u16, String> {
        match self.remote {
            Some(r) => nex_core::there::free_port(&r.server),
            None => free_port(),
        }
    }

    /// What a program says, on both its outputs.
    fn output_of(&self, program: &str, args: &[&str]) -> Option<String> {
        let Some(r) = self.remote else {
            return output_of(program, args, &self.tools.env);
        };
        let words: Vec<String> = std::iter::once(&program)
            .chain(args)
            .map(|a| nex_core::ssh::quote(a))
            .collect();
        let script = format!(
            "cd -- {} && {{ {} </dev/null 2>&1; true; }}",
            nex_core::ssh::quote(&r.dir),
            words.join(" ")
        );
        nex_core::there::run(&r.server, &script).ok()
    }

    /// An adapter that talks over its standard streams, or over `port`.
    fn start(&self, program: &str, args: Vec<String>, port: Option<u16>) -> AdapterStart {
        AdapterStart {
            program: Some(PathBuf::from(program)),
            args,
            cwd: Some(PathBuf::from(self.dir())),
            tcp: port.map(|p| ("127.0.0.1".to_string(), p, Some(Duration::from_secs(20)))),
            server: self.remote.map(|r| r.server.clone()),
            env: self.tools.env.clone(),
        }
    }

    /// A debug adapter NotepadEX downloads the first time it is needed;
    /// that of a server is copied there.
    fn adapter(
        &self,
        id: &str,
        name: &str,
        d: &nex_lsp::servers::Download,
        tell: &dyn Fn(Event),
    ) -> Result<String, Problem> {
        let dir = self
            .tools
            .install
            .as_deref()
            .ok_or_else(|| format!("There is no folder to keep {name} in."))?;
        let (platform, dir) = match self.remote {
            Some(r) => {
                let p = nex_core::there::platform(&r.server)?;
                (p, dir.join(p))
            }
            None => (nex_lsp::install::platform(), dir.to_path_buf()),
        };
        let have = || nex_lsp::install::downloaded(&dir, id);
        let program = match have() {
            Some(p) => p,
            None => {
                tell(Event::Line(format!("Downloading {name}...")));
                nex_lsp::install::download_for(platform, id, d, &dir, true)
                    .map_err(|e| format!("{name} could not be downloaded: {e}"))?;
                have().ok_or_else(|| format!("{name} was downloaded but not found."))?
            }
        };
        let Some(r) = self.remote else {
            return Ok(program.display().to_string());
        };
        let top = dir.join(id);
        let there =
            nex_ext_host::there::push(&r.server, &top, &format!("debug-adapters/{id}"), &|l| {
                tell(Event::Line(l))
            })?;
        let rel = program.strip_prefix(&top).unwrap_or(&program);
        Ok(format!("{there}/{}", super::model::slashes(rel)))
    }
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| e.to_string())
}

fn output_of(program: &str, args: &[&str], env: &[(String, String)]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null());
    nex_lsp::install::hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some(text)
}

/// The test program of a crate that holds test `name`, built first.
fn cargo_program(
    side: &Side,
    project: &Project,
    id: &CaseId,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<String, Problem> {
    let mut args = strings(&["test", "--no-run", "--message-format=json"]);
    args.extend(cargo_target_args(project, &id.container));
    let mut env = side.tools.env.clone();
    env.push(("CARGO_TERM_COLOR".into(), "never".into()));
    let step = Step {
        program: side.tools.program("cargo"),
        args,
        env,
        reads: Reads::Nothing,
        quiet: false,
    };
    tell(Event::Line(shown_command(&step)));
    let mut programs = Vec::new();
    let line = |l: String| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else {
            tell(Event::Line(report::plain(&l)));
            return;
        };
        if let Some(said) = v["message"]["rendered"].as_str() {
            for l in said.lines() {
                tell(Event::Line(report::plain(l)));
            }
        }
        if let (Some(e), Some(true)) = (v["executable"].as_str(), v["profile"]["test"].as_bool()) {
            programs.push(e.to_string());
        }
    };
    let ok = match (side.remote, &side.tools.there) {
        (Some(remote), Some(there)) => run_step_there(&step, remote, there, stop, line, |_| {})?.0,
        _ => run_step(&step, &project.dir, stop, line, || {})?,
    };
    if !ok {
        return Err("The tests did not compile: see the log.".to_string().into());
    }
    // the library and the program are both "unit tests"
    let line = format!("{}: test", id.path.join("::"));
    let holds = |p: &String| {
        side.output_of(p, &["--list"])
            .is_some_and(|t| t.lines().any(|l| l == line))
    };
    let found = match programs.as_slice() {
        [one] => Some(one.clone()),
        many => many.iter().find(|p| holds(p)).cloned(),
    };
    found.ok_or_else(|| "The test program was not found.".to_string().into())
}

/// What the debugger starts for test `id`, where its project is.
/// Breakpoints and watches are added by the debugger.
pub fn debug(
    project: &Project,
    id: &CaseId,
    tools: &Tools,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<nex_ext_host::dap::SessionStart, Problem> {
    use nex_ext_host::dap::SessionStart;
    use serde_json::json;
    let mut tools = tools.clone();
    let mut _scratch = None;
    if let Some(r) = &project.remote {
        let there = prepare_there(project, r)?;
        _scratch = Some(ScratchThere(r.server.clone(), there.scratch.clone()));
        tools.python = there.python.clone();
        tools.there = Some(there);
    }
    let tools = &tools;
    let side = Side {
        tools,
        remote: project.remote.as_ref(),
        dir: project.dir.clone(),
    };
    let start = |id: &str, adapter: AdapterStart, configuration: serde_json::Value| SessionStart {
        adapter_id: id.into(),
        adapter,
        request: "launch".into(),
        configuration,
        ..Default::default()
    };
    match project.framework {
        Framework::Pytest => {
            let has = side.output_of(&tools.python, &["-c", "import debugpy, pytest"]);
            let has = has.ok_or_else(|| format!("{} did not start.", tools.python))?;
            let there = project.remote.is_some();
            if let Some(p) = has.lines().find_map(|l| missing(l, &tools.python, there)) {
                return Err(p);
            }
            let adapter = side.start(&tools.python, strings(&["-m", "debugpy.adapter"]), None);
            let test = pytest_id(id);
            Ok(start(
                "debugpy",
                adapter,
                json!({
                    "type": "debugpy", "request": "launch", "name": "pytest",
                    "module": "pytest", "args": [test, "-s", "--color=no", "--no-header"],
                    "cwd": side.dir(), "python": [tools.python],
                    "console": "internalConsole", "justMyCode": true,
                }),
            ))
        }
        Framework::Go => {
            let dlv = side.which("dlv").or_else(|| {
                let path = side.output_of(&tools.program("go"), &["env", "GOPATH"])?;
                // a login shell may greet before it
                let path = path.lines().last()?.trim();
                if side.remote.is_some() {
                    let dlv = format!("{path}/bin/dlv");
                    let said = side.output_of(&dlv, &["version"])?;
                    return said.contains("Delve").then_some(dlv);
                }
                let name = if cfg!(windows) { "dlv.exe" } else { "dlv" };
                let dlv = Path::new(path).join("bin").join(name);
                dlv.is_file().then(|| dlv.display().to_string())
            });
            let dlv = dlv.ok_or_else(|| Problem {
                text: "Debugging Go tests needs Delve.".into(),
                fix: Some((
                    "Install Delve".into(),
                    "go install github.com/go-delve/delve/cmd/dlv@latest".into(),
                )),
            })?;
            let port = side.free_port()?;
            let args = vec!["dap".into(), format!("--listen=127.0.0.1:{port}")];
            let adapter = side.start(&dlv, args, Some(port));
            let chosen = by_container(std::slice::from_ref(id));
            let run = go_pattern(&chosen).unwrap_or_default();
            Ok(start(
                "delve",
                adapter,
                json!({
                    "request": "launch", "mode": "test", "name": "go test",
                    "program": side.join(&id.container),
                    "cwd": side.join(&id.container),
                    "outputMode": "remote",
                    "args": ["-test.v", "-test.run", run],
                }),
            ))
        }
        Framework::Cargo => {
            if id.container == "doc" {
                return Err("Doc tests cannot be debugged.".to_string().into());
            }
            let exe = cargo_program(&side, project, id, stop, tell)?;
            let args = json!([
                id.path.join("::"),
                "--exact",
                "--nocapture",
                "--include-ignored"
            ]);
            let config = json!({
                "request": "launch", "name": "cargo test", "type": "lldb",
                "program": exe, "args": args, "cwd": side.dir(),
                "terminal": "console",
            });
            if let Some(lldb) = side.which("lldb-dap") {
                return Ok(start(
                    "lldb-dap",
                    side.start(&lldb, Vec::new(), None),
                    config,
                ));
            }
            // not an installed GDB or lldb-dap: the one of Ubuntu 24.04 runs
            // the program before the breakpoints are in, the other crashes
            let codelldb = side.adapter("codelldb", "CodeLLDB", &CODELLDB, tell)?;
            let port = side.free_port()?;
            let args = vec!["--port".into(), port.to_string()];
            let adapter = side.start(&codelldb, args, Some(port));
            Ok(start("codelldb", adapter, config))
        }
        Framework::Jest | Framework::Vitest => {
            let tool = js_tool(project, tools)?;
            let node = match side.remote {
                Some(r) => side.which("node").ok_or_else(|| {
                    let server = nex_core::there::label(&r.server);
                    format!("Node.js was not found on {server}.")
                })?,
                None => tools.program("node"),
            };
            let server = side.adapter("js-debug", "the JavaScript debugger", &JS_DEBUG, tell)?;
            let port = side.free_port()?;
            let mut args = js_args(project, std::slice::from_ref(id));
            if project.framework == Framework::Vitest {
                args.extend(strings(&["--no-file-parallelism", "--test-timeout=0"]));
            } else {
                args.extend(strings(&["--runInBand", "--testTimeout=100000000"]));
            }
            let own = vec![server, port.to_string(), "127.0.0.1".into()];
            let adapter = side.start(&node, own, Some(port));
            Ok(start(
                "pwa-node",
                adapter,
                json!({
                    "type": "pwa-node", "request": "launch", "name": project.framework.name(),
                    "program": tool, "args": args, "cwd": side.dir(),
                    "runtimeExecutable": node, "console": "internalConsole",
                    "autoAttachChildProcesses": true, "outputCapture": "std",
                    "skipFiles": ["<node_internals>/**", "**/node_modules/**"],
                }),
            ))
        }
    }
}

/// Starts `work` on a thread; its events go to the channel, each with a
/// repaint.
pub fn spawn(
    tx: Sender<Event>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    work: impl FnOnce(&AtomicBool, &dyn Fn(Event)) + Send + 'static,
) {
    std::thread::spawn(move || {
        work(&stop, &|e| {
            let _ = tx.send(e);
            ctx.request_repaint();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::super::model::tests::{id, project};
    use super::*;

    fn args(p: &Project, selection: &[CaseId], covered: bool) -> Vec<String> {
        let tools = Tools {
            python: "python3".into(),
            scratch: PathBuf::from("/s"),
            install: None,
            env: Vec::new(),
            there: None,
        };
        plan(p, selection, covered, &tools)
            .unwrap()
            .steps
            .iter()
            .map(|s| s.args.join(" ").replace(r"/s\", "/s/"))
            .collect()
    }

    #[test]
    fn cargo_commands() {
        let p = project(
            super::super::model::Framework::Cargo,
            &[
                (
                    "src/lib.rs",
                    "mod tests {\n#[test]\nfn a() {}\n#[test]\n#[ignore]\nfn slow() {}\n}\n#[rstest]\nfn many() {}",
                ),
                ("tests/api.rs", "#[test]\nfn b() {}"),
            ],
        );
        assert_eq!(args(&p, &[], false), ["test --no-fail-fast"]);
        assert_eq!(
            args(&p, &[id("src", &["tests"]), id("tests/api.rs", &[])], false),
            [
                "test --no-fail-fast --lib -- --exact tests::a tests::slow",
                "test --no-fail-fast --test api"
            ]
        );
        assert_eq!(
            args(&p, &[id("src", &["tests", "slow"])], false),
            ["test --no-fail-fast --lib -- --exact --include-ignored tests::slow"]
        );
        assert_eq!(
            args(&p, &[id("src", &["many"])], true),
            [
                "llvm-cov clean --profraw-only",
                "llvm-cov --no-report --no-fail-fast --lib -- many",
                "llvm-cov report --lcov --output-path /s/lcov.info"
            ]
        );
    }

    #[test]
    fn pytest_and_go_commands() {
        let p = project(
            Framework::Pytest,
            &[("t/test_a.py", "class TestC:\n  def test_b(self): pass\n")],
        );
        assert_eq!(
            args(&p, &[id("t/test_a.py", &["TestC", "test_b", "[1]"])], false),
            ["-m pytest -p notepadex_pytest_plugin --color=no t/test_a.py::TestC::test_b[1]"]
        );
        let p = project(
            Framework::Go,
            &[("a/a_test.go", "package a\nfunc TestX(t *testing.T) {}")],
        );
        assert_eq!(args(&p, &[], false), ["test -json ./..."]);
        assert_eq!(
            args(&p, &[id("a", &["TestX", "one.two"])], false),
            ["test -json -run ^TestX$/^one\\.two$ ./a"]
        );
        assert_eq!(
            args(
                &p,
                &[id("a", &["TestX", "one"]), id(".", &["TestY"])],
                false
            ),
            ["test -json -run ^(TestX|TestY)$ . ./a"]
        );
        assert_eq!(args(&p, &[id("a", &[])], false), ["test -json ./a"]);
    }

    #[test]
    fn javascript_names() {
        let p = project(
            Framework::Vitest,
            &[(
                "a.test.js",
                "describe('d (x)', () => { it.each([1])('n %i', () => {}); it('y', () => {}) })",
            )],
        );
        let of = |ids: &[CaseId]| js_args(&p, ids).join(" ");
        assert_eq!(of(&[]), "run");
        assert_eq!(of(&[id("a.test.js", &[])]), "run a.test.js");
        assert_eq!(
            of(&[id("a.test.js", &["d (x)"])]),
            "run -t ^(d \\(x\\)( > | )) a.test.js"
        );
        assert_eq!(
            of(&[
                id("a.test.js", &["d (x)", "n %i"]),
                id("a.test.js", &["d (x)", "y"])
            ]),
            "run -t ^(d \\(x\\)( > | )n [\\s\\S]*$|d \\(x\\)( > | )y$) a.test.js"
        );
    }

    #[test]
    fn long_selections_are_split() {
        let names: Vec<String> = (0..3000).map(|i| format!("module::test_{i:05}")).collect();
        let c = chunks(names.clone(), MAX_LINE);
        assert!(c.len() > 1);
        assert_eq!(c.concat(), names);
        assert!(chunks(Vec::new(), MAX_LINE).is_empty());
    }

    #[test]
    fn missing_tools_are_told() {
        let p = missing(
            "/usr/bin/python3: No module named coverage",
            "python3",
            false,
        )
        .unwrap();
        assert_eq!(p.fix.unwrap().1, "python3 -m pip install coverage");
        assert!(missing("error: no such command: `llvm-cov`", "", false).is_some());
        assert!(missing("No module named pytester", "", false).is_none());
    }

    /// With the real tools: NOTEPADEX_TESTS_DEMO names a folder of projects
    /// whose packages are installed. Every test of them is run, then run
    /// with coverage, and (NOTEPADEX_TESTS_DEBUG=1; "only" for nothing else) the first one of each
    /// is stopped by the debugger on its last line.
    #[test]
    fn real_projects() {
        use super::super::model::Outcome;
        use super::super::Status;
        let Some(root) = std::env::var_os("NOTEPADEX_TESTS_DEMO") else {
            return;
        };
        let debugs = std::env::var_os("NOTEPADEX_TESTS_DEBUG").is_some();
        // sftp://user@host:port/path: the same on a server
        let url = root.to_str().and_then(crate::sftp::parse_url);
        let projects = match &url {
            Some((server, path)) => {
                let listing = super::super::place::list(server, path).unwrap();
                let root = nex_core::ssh::local_of(server, path);
                super::super::model::scan_remote(&root, listing)
            }
            None => super::super::model::scan(&[PathBuf::from(root)]),
        };
        let tools = |p: &Project| {
            let own = p.dir.join(".venv/bin/python");
            Tools {
                python: if own.exists() {
                    own.display().to_string()
                } else {
                    "python3".into()
                },
                scratch: scratch_dir(),
                install: Some(std::env::temp_dir().join("notepadex-adapters")),
                env: Vec::new(),
                there: None,
            }
        };
        let stop = AtomicBool::new(false);
        for mut p in projects {
            println!("== {} ({})", p.name, p.framework.name());
            if std::env::var("NOTEPADEX_TESTS_DEBUG").is_ok_and(|v| v == "only") {
                debug_first(&p, &tools(&p));
                continue;
            }
            let go = |p: &mut Project, ids: &[CaseId], covered: bool| {
                let events = std::cell::RefCell::new(Vec::new());
                p.start(ids);
                run(p, ids, covered, &tools(p), &stop, &|e| {
                    events.borrow_mut().push(e)
                });
                let mut log = String::new();
                for e in events.into_inner() {
                    match e {
                        Event::Line(l) => log.push_str(&format!("{l}\n")),
                        Event::Report((id, o)) => p.report(id, o),
                        Event::Coverage(files) => {
                            for (f, c) in files {
                                println!("{}: {}/{}", f.display(), c.covered(), c.lines.len());
                            }
                        }
                        Event::Done(problem) => assert_eq!(problem, None, "{log}"),
                        Event::Debug(_) => unreachable!(),
                    }
                }
                p.finish();
            };
            go(&mut p, &[], false);
            // each test on its own gets the same result
            let whole = p.clone();
            let all = &whole.results;
            for (id, o) in all {
                p = whole.clone();
                if o.status == Status::Skipped {
                    continue;
                }
                p.results.retain(|k, _| k == id);
                go(&mut p, std::slice::from_ref(id), false);
                let status =
                    |r: &std::collections::HashMap<CaseId, Outcome>| r.get(id).map(|o| o.status);
                assert_eq!(status(&p.results), status(all), "{id:?}");
                let ran = |o: &Outcome| matches!(o.status, Status::Passed | Status::Failed);
                let others = p.results.iter().filter(|(k, o)| *k != id && ran(o));
                for (other, _) in others {
                    let inside =
                        other.path.starts_with(&id.path) || id.path.starts_with(&other.path);
                    assert!(inside, "{id:?} ran {other:?} too");
                }
            }
            p = whole.clone();
            go(&mut p, &[], true);
            let tree = super::super::model::tree(std::slice::from_ref(&p), "", false);
            for n in &tree.nodes {
                println!("{}{} {:?}", "  ".repeat(n.depth), n.label, n.status);
            }
            for (id, o) in &p.results {
                if let Some((f, l, _)) = &o.at {
                    println!("{:?} at {}:{}: {}", id.path, f.display(), l + 1, o.message);
                }
            }
            assert!(tree.passed > 0 && tree.failed > 0);
            if debugs {
                debug_first(&p, &tools(&p));
            }
        }
    }

    /// Stop ends the tests on the server too
    /// (`NOTEPADEX_SFTP_TEST=user@host:port`, with pytest there).
    #[test]
    fn stops_on_a_server() {
        use nex_core::ssh::{local_of, run as there, Server};
        let Ok(target) = std::env::var("NOTEPADEX_SFTP_TEST") else {
            return;
        };
        let server = Server::parse(&target).unwrap();
        let dir = there(&server, "mktemp -d").unwrap().trim().to_string();
        // a number no other process has on its command line
        let long = format!("{}.5", 86_000 + std::process::id() % 1000);
        let text = format!(
            "import subprocess\\ndef test_a(): pass\\ndef test_b(): subprocess.run([\"sleep\", \"{long}\"])\\n"
        );
        there(
            &server,
            &format!("printf {} > {dir}/test_x.py", nex_core::ssh::quote(&text)),
        )
        .unwrap();
        let listing = super::super::place::list(&server, &dir).unwrap();
        let p = super::super::model::scan_remote(&local_of(&server, &dir), listing).remove(0);
        let sleeps = || {
            let list = there(&server, "ps -eo args").unwrap();
            list.lines()
                .filter(|l| *l == format!("sleep {long}"))
                .count()
        };
        let stop = AtomicBool::new(false);
        let stopped = std::cell::Cell::new(false);
        run(&p, &[], false, &Tools::default(), &stop, &|e| match e {
            // the first test is told of while the second one runs
            Event::Report((id, o)) if id.path == ["test_a"] => {
                if o.status == super::super::Status::Passed {
                    std::thread::sleep(Duration::from_millis(700));
                    assert_eq!(sleeps(), 1);
                    stop.store(true, Ordering::Relaxed);
                }
            }
            Event::Done(problem) => stopped.set(problem.is_some_and(|p| p.text == "Stopped")),
            _ => {}
        });
        assert!(stopped.get());
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(sleeps(), 0);
        there(&server, &format!("rm -rf {dir}")).unwrap();
    }

    fn debug_first(p: &Project, tools: &Tools) {
        use nex_ext_host::dap::{Command, Session, SourceBreakpoint, Update};
        let stop = AtomicBool::new(false);
        let c = p
            .cases
            .iter()
            .find(|c| c.found && !c.group && !c.ignored)
            .unwrap();
        let mut start = debug(p, &c.id, tools, &stop, &|e| {
            if let Event::Line(l) = e {
                println!("{l}");
            }
        })
        .unwrap();
        let line = c.line + 2;
        start
            .breakpoints
            .insert(c.file.clone(), vec![SourceBreakpoint::at(line)]);
        let mut sessions = vec![Session::start(start, || {})];
        let deadline = std::time::Instant::now() + Duration::from_secs(40);
        let mut said = String::new();
        while std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            for i in 0..sessions.len() {
                while let Ok(u) = sessions[i].updates.try_recv() {
                    match u {
                        Update::Child(s) => sessions.push(Session::start(*s, || {})),
                        Update::Stopped { frames, .. } => {
                            println!("stopped: {:?}", frames.first());
                            assert_eq!(frames[0].line, line, "{said}");
                            for s in &sessions {
                                s.send(Command::Stop);
                            }
                            std::thread::sleep(Duration::from_secs(1));
                            return;
                        }
                        u => said.push_str(&format!("{u:?}\n")),
                    }
                }
            }
        }
        panic!("{} did not stop: {said}", p.framework.name());
    }
}
