//! Runs the tests: the commands for what was chosen, a thread that runs
//! them and reads what they say, and what the debugger is to start for a
//! test.

use super::coverage::{self, FileCoverage, Format};
use super::model::{title_pattern, Case, CaseId, Framework, Project};
use super::report::{self, Report};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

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
    pub coverage: Option<(Format, PathBuf)>,
}

/// The programs and folders a plan is made with.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// The Python of the project.
    pub python: String,
    /// A folder of the run's own, for the reports.
    pub scratch: PathBuf,
    /// Where NotepadEX keeps the debug adapters it downloads.
    pub install: Option<PathBuf>,
}

/// Longer command lines than this are split (Windows allows 32,767
/// characters).
const MAX_LINE: usize = 24_000;

fn chunks(names: Vec<String>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut size = MAX_LINE;
    for n in names {
        size += n.len() + 3;
        if size > MAX_LINE {
            out.push(Vec::new());
            size = n.len();
        }
        if let Some(last) = out.last_mut() {
            last.push(n);
        }
    }
    out
}

/// The program `cargo`, `node`... also where a GUI's PATH misses it.
fn program(name: &str) -> String {
    nex_lsp::install::which(name, None, "")
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| name.to_string())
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

fn cargo_args(project: &Project, container: &str, ids: &[&CaseId]) -> Vec<Vec<String>> {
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
    chunks(names)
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

fn js_tool(project: &Project) -> Result<PathBuf, Problem> {
    let (module, file) = match project.framework {
        Framework::Vitest => ("vitest", "vitest/vitest.mjs"),
        _ => ("jest", "jest/bin/jest.js"),
    };
    node_module(&project.dir, file).ok_or_else(|| Problem {
        text: format!("{module} is not installed in {}.", project.dir.display()),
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
    let scratch = |name: &str| tools.scratch.join(name);
    let text = |p: &Path| p.display().to_string();
    match project.framework {
        Framework::Cargo => {
            let mut runs = Vec::new();
            for (container, ids) in by_container(selection) {
                if container != "doc" || !covered {
                    runs.extend(cargo_args(project, container, &ids));
                }
            }
            if selection.is_empty() {
                runs.push(Vec::new());
            }
            let step = |args: Vec<String>, reads: Reads| Step {
                program: program("cargo"),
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
                for run in cargo_args(project, "doc", &ids) {
                    let mut args = strings(&["test", "--no-fail-fast"]);
                    args.extend(run);
                    steps.push(step(args, Reads::Cargo));
                }
            }
            if covered {
                let out = scratch("lcov.info");
                let mut args = strings(&["llvm-cov", "report", "--lcov", "--output-path"]);
                args.push(text(&out));
                steps.push(step(args, Reads::Nothing));
                coverage = Some((Format::Lcov, out));
            }
        }
        Framework::Go => {
            let mut args = strings(&["test", "-json"]);
            if covered {
                let out = scratch("cover.out");
                args.push(format!("-coverprofile={}", text(&out)));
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
                program: program("go"),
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
                chunks(ids)
            };
            let plugin = scratch("plugin");
            let path = std::env::var_os("PYTHONPATH").unwrap_or_default();
            let path = std::iter::once(plugin).chain(std::env::split_paths(&path));
            let path = std::env::join_paths(path).unwrap_or_default();
            let mut env = vec![
                (
                    "PYTHONPATH".to_string(),
                    path.to_string_lossy().into_owned(),
                ),
                (
                    "NOTEPADEX_TEST_REPORT".into(),
                    text(&scratch("report.jsonl")),
                ),
                ("PYTHONIOENCODING".into(), "utf-8".into()),
            ];
            if covered {
                env.push(("COVERAGE_FILE".into(), text(&scratch("coverage.db"))));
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
                args.push(text(&out));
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
            let mut args = vec![text(&js_tool(project)?)];
            args.extend(js_args(project, selection));
            let out = text(&scratch("report.json"));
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
                    if node_module(&project.dir, "@vitest/coverage-v8").is_none()
                        && node_module(&project.dir, "@vitest/coverage-istanbul").is_none()
                    {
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
                    args.push(format!("--coverage.reportsDirectory={}", text(&dir)));
                } else {
                    args.extend(strings(&["--coverage", "--coverageReporters=lcovonly"]));
                    args.push(format!("--coverageDirectory={}", text(&dir)));
                }
                coverage = Some((Format::Lcov, dir.join("lcov.info")));
            }
            steps.push(Step {
                program: program("node"),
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
fn missing(line: &str, python: &str) -> Option<Problem> {
    let python = if python.contains(' ') {
        if cfg!(windows) {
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
            if cfg!(windows) {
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
    let plan = plan(project, selection, covered, tools)?;
    let _scratch = prepare(tools)?;
    let report_file = tools.scratch.join("report.jsonl");
    let mut read = 0; // how much of the plugin's file was taken in
    let mut any = false;
    let mut problem = None;
    let mut failed = false;
    for step in &plan.steps {
        if !step.quiet {
            tell(Event::Line(shown_command(step)));
        }
        let mut cargo = report::Cargo::new(&project.dir);
        let mut go = report::Go::new(&project.dir, &project.module);
        let mut kept = Vec::new();
        let reported = std::cell::Cell::new(false);
        let ok = run_step(
            step,
            &project.dir,
            stop,
            |raw| {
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
                        problem = missing(&t, &tools.python);
                    }
                    if step.quiet {
                        kept.push(t);
                    } else {
                        tell(Event::Line(t));
                    }
                }
            },
            || {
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
                for l in String::from_utf8_lossy(new).lines() {
                    if let Some(r) = report::pytest(l, &project.dir) {
                        reported.set(true);
                        tell(Event::Report(r));
                    }
                }
            },
        )?;
        for r in cargo.end() {
            tell(Event::Report(r));
        }
        if step.reads == Reads::Javascript {
            let file = tools.scratch.join("report.json");
            let text = std::fs::read_to_string(file).unwrap_or_default();
            for r in report::javascript(&text, &project.dir) {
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
        if any || file.is_file() {
            let found = coverage::load(*format, file, &project.dir, &project.module)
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

/// A debug adapter NotepadEX downloads the first time it is needed.
fn adapter(
    id: &str,
    name: &str,
    d: &nex_lsp::servers::Download,
    tools: &Tools,
    tell: &dyn Fn(Event),
) -> Result<PathBuf, Problem> {
    let dir = tools
        .install
        .as_deref()
        .ok_or_else(|| format!("There is no folder to keep {name} in."))?;
    if let Some(p) = nex_lsp::install::which(id, Some(dir), id).filter(|p| p.starts_with(dir)) {
        return Ok(p);
    }
    tell(Event::Line(format!("Downloading {name}...")));
    nex_lsp::install::download(id, d, dir, true)
        .map_err(|e| format!("{name} could not be downloaded: {e}"))?;
    nex_lsp::install::which(id, Some(dir), id)
        .filter(|p| p.starts_with(dir))
        .ok_or_else(|| format!("{name} was downloaded but not found.").into())
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| e.to_string())
}

fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null());
    nex_lsp::install::hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some(text)
}

/// The test program of a crate that holds test `name`, built first.
fn cargo_program(
    project: &Project,
    id: &CaseId,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<PathBuf, Problem> {
    let mut args = strings(&["test", "--no-run", "--message-format=json"]);
    args.extend(cargo_target_args(project, &id.container));
    let step = Step {
        program: program("cargo"),
        args,
        env: vec![("CARGO_TERM_COLOR".into(), "never".into())],
        reads: Reads::Nothing,
        quiet: false,
    };
    tell(Event::Line(shown_command(&step)));
    let mut programs = Vec::new();
    let ok = run_step(
        &step,
        &project.dir,
        stop,
        |l| {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else {
                tell(Event::Line(report::plain(&l)));
                return;
            };
            if let Some(said) = v["message"]["rendered"].as_str() {
                for l in said.lines() {
                    tell(Event::Line(report::plain(l)));
                }
            }
            if let (Some(e), Some(true)) =
                (v["executable"].as_str(), v["profile"]["test"].as_bool())
            {
                programs.push(PathBuf::from(e));
            }
        },
        || {},
    )?;
    if !ok {
        return Err("The tests did not compile: see the log.".to_string().into());
    }
    // the library and the program are both "unit tests"
    let line = format!("{}: test", id.path.join("::"));
    let holds = |p: &PathBuf| {
        output_of(&p.display().to_string(), &["--list"])
            .is_some_and(|t| t.lines().any(|l| l == line))
    };
    let found = match programs.as_slice() {
        [one] => Some(one.clone()),
        many => many.iter().find(|p| holds(p)).cloned(),
    };
    found.ok_or_else(|| "The test program was not found.".to_string().into())
}

/// What the debugger starts for test `id`. Breakpoints and watches are
/// added by the debugger.
pub fn debug(
    project: &Project,
    id: &CaseId,
    tools: &Tools,
    stop: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<nex_ext_host::dap::SessionStart, Problem> {
    use nex_ext_host::dap::{AdapterStart, SessionStart};
    use serde_json::json;
    let cwd = Some(project.dir.clone());
    let start = |id: &str, adapter: AdapterStart, configuration: serde_json::Value| SessionStart {
        adapter_id: id.into(),
        adapter,
        request: "launch".into(),
        configuration,
        ..Default::default()
    };
    let local = |port| Some(("127.0.0.1".to_string(), port, Some(Duration::from_secs(20))));
    match project.framework {
        Framework::Pytest => {
            let has = output_of(&tools.python, &["-c", "import debugpy, pytest"]);
            let has = has.ok_or_else(|| format!("{} did not start.", tools.python))?;
            if let Some(p) = has.lines().find_map(|l| missing(l, &tools.python)) {
                return Err(p);
            }
            let adapter = AdapterStart {
                program: Some(PathBuf::from(&tools.python)),
                args: strings(&["-m", "debugpy.adapter"]),
                cwd: cwd.clone(),
                ..Default::default()
            };
            let test = pytest_id(id);
            Ok(start(
                "debugpy",
                adapter,
                json!({
                    "type": "debugpy", "request": "launch", "name": "pytest",
                    "module": "pytest", "args": [test, "-s", "--color=no", "--no-header"],
                    "cwd": project.dir, "python": [tools.python],
                    "console": "internalConsole", "justMyCode": true,
                }),
            ))
        }
        Framework::Go => {
            let dlv = nex_lsp::install::which("dlv", None, "").or_else(|| {
                let path = output_of(&program("go"), &["env", "GOPATH"])?;
                let name = if cfg!(windows) { "dlv.exe" } else { "dlv" };
                Some(Path::new(path.trim()).join("bin").join(name)).filter(|p| p.is_file())
            });
            let dlv = dlv.ok_or_else(|| Problem {
                text: "Debugging Go tests needs Delve.".into(),
                fix: Some((
                    "Install Delve".into(),
                    "go install github.com/go-delve/delve/cmd/dlv@latest".into(),
                )),
            })?;
            let port = free_port()?;
            let adapter = AdapterStart {
                program: Some(dlv),
                args: vec!["dap".into(), format!("--listen=127.0.0.1:{port}")],
                cwd: cwd.clone(),
                tcp: local(port),
                ..Default::default()
            };
            let chosen = by_container(std::slice::from_ref(id));
            let run = go_pattern(&chosen).unwrap_or_default();
            Ok(start(
                "delve",
                adapter,
                json!({
                    "request": "launch", "mode": "test", "name": "go test",
                    "program": project.dir.join(&id.container),
                    "cwd": project.dir.join(&id.container),
                    "outputMode": "remote",
                    "args": ["-test.v", "-test.run", run],
                }),
            ))
        }
        Framework::Cargo => {
            if id.container == "doc" {
                return Err("Doc tests cannot be debugged.".to_string().into());
            }
            let exe = cargo_program(project, id, stop, tell)?;
            let args = json!([
                id.path.join("::"),
                "--exact",
                "--nocapture",
                "--include-ignored"
            ]);
            let config = json!({
                "request": "launch", "name": "cargo test", "type": "lldb",
                "program": exe, "args": args, "cwd": project.dir,
                "terminal": "console",
            });
            if let Some(lldb) = nex_lsp::install::which("lldb-dap", None, "") {
                let adapter = AdapterStart {
                    program: Some(lldb),
                    cwd: cwd.clone(),
                    ..Default::default()
                };
                return Ok(start("lldb-dap", adapter, config));
            }
            // not an installed GDB or lldb-dap: the one of Ubuntu 24.04 runs
            // the program before the breakpoints are in, the other crashes
            let codelldb = adapter("codelldb", "CodeLLDB", &CODELLDB, tools, tell)?;
            let port = free_port()?;
            let adapter = AdapterStart {
                program: Some(codelldb),
                args: vec!["--port".into(), port.to_string()],
                cwd: cwd.clone(),
                tcp: local(port),
                ..Default::default()
            };
            Ok(start("codelldb", adapter, config))
        }
        Framework::Jest | Framework::Vitest => {
            let tool = js_tool(project)?;
            let server = adapter(
                "js-debug",
                "the JavaScript debugger",
                &JS_DEBUG,
                tools,
                tell,
            )?;
            let port = free_port()?;
            let mut args = js_args(project, std::slice::from_ref(id));
            if project.framework == Framework::Vitest {
                args.extend(strings(&["--no-file-parallelism", "--test-timeout=0"]));
            } else {
                args.extend(strings(&["--runInBand", "--testTimeout=100000000"]));
            }
            let node = program("node");
            let adapter = AdapterStart {
                program: Some(PathBuf::from(&node)),
                args: vec![
                    server.display().to_string(),
                    port.to_string(),
                    "127.0.0.1".into(),
                ],
                cwd: cwd.clone(),
                tcp: local(port),
                ..Default::default()
            };
            Ok(start(
                "pwa-node",
                adapter,
                json!({
                    "type": "pwa-node", "request": "launch", "name": project.framework.name(),
                    "program": tool, "args": args, "cwd": project.dir,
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
        let c = chunks(names.clone());
        assert!(c.len() > 1);
        assert_eq!(c.concat(), names);
        assert!(chunks(Vec::new()).is_empty());
    }

    #[test]
    fn missing_tools_are_told() {
        let p = missing("/usr/bin/python3: No module named coverage", "python3").unwrap();
        assert_eq!(p.fix.unwrap().1, "python3 -m pip install coverage");
        assert!(missing("error: no such command: `llvm-cov`", "").is_some());
        assert!(missing("No module named pytester", "").is_none());
    }

    /// With the real tools: NOTEPADEX_TESTS_DEMO names a folder of projects
    /// whose packages are installed. Every test of them is run, then run
    /// with coverage, and (NOTEPADEX_TESTS_DEBUG=1) the first one of each
    /// is stopped by the debugger on its last line.
    #[test]
    fn real_projects() {
        use super::super::model::Outcome;
        use super::super::Status;
        let Some(root) = std::env::var_os("NOTEPADEX_TESTS_DEMO") else {
            return;
        };
        let debugs = std::env::var_os("NOTEPADEX_TESTS_DEBUG").is_some();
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
            }
        };
        let stop = AtomicBool::new(false);
        for mut p in super::super::model::scan(&[PathBuf::from(root)]) {
            println!("== {} ({})", p.name, p.framework.name());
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
