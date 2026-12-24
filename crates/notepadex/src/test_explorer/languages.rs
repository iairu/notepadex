//! The commands that run the tests of Java, C#, C++, PHP and Ruby
//! projects, and what a debugger is to start for one of them.

use super::coverage::Format;
use super::model::{Case, CaseId, Framework, Project};
use super::run::Fix;
use super::run::{
    by_container, chunks, strings, title_pattern_exact, Files, Plan, Problem, Reads, Step, Tools,
};
use std::path::Path;

/// The container of the tests that only CTest knows.
pub const CTEST: &str = "CTest";

const JACOCO: &str = "org.jacoco:jacoco-maven-plugin:0.8.13";

/// The file our plugin for a tool has in the run's folder, and its text.
pub fn plugin(framework: Framework) -> (&'static str, &'static str) {
    match framework {
        Framework::Gradle => ("notepadex.gradle", include_str!("gradle_init.gradle")),
        Framework::RSpec | Framework::Minitest => {
            ("notepadex_tests.rb", include_str!("ruby_plugin.rb"))
        }
        _ => (
            "notepadex_pytest_plugin.py",
            include_str!("pytest_plugin.py"),
        ),
    }
}

/// What stands between the names of nested classes, and between a
/// namespace and a class, in the names a tool uses.
fn separators(framework: Framework) -> (&'static str, &'static str) {
    match framework {
        Framework::Dotnet => (".", "+"),
        Framework::PhpUnit | Framework::Pest => ("\\", "\\"),
        Framework::RSpec | Framework::Minitest => ("::", "::"),
        _ => (".", "$"),
    }
}

/// The full name of the class `path` in `scope`.
pub fn class_name(framework: Framework, scope: &str, path: &[String]) -> String {
    let (after_scope, nested) = separators(framework);
    let class = path.join(nested);
    if scope.is_empty() {
        class
    } else {
        format!("{scope}{after_scope}{class}")
    }
}

/// Something to run: a class, or a test of it.
struct Target {
    class: String,
    method: Option<String>,
    many: bool,
}

/// The classes and tests a selection is, for the tools that name them so.
fn targets(project: &Project, selection: &[CaseId]) -> Vec<Target> {
    let name = |c: &Case, n: usize| class_name(project.framework, &c.scope, &c.id.path[..n]);
    let mut out: Vec<Target> = Vec::new();
    for id in selection {
        if id.path.is_empty() {
            let tops = project.cases.iter().filter(|c| {
                c.found && c.group && c.id.path.len() == 1 && c.id.container == id.container
            });
            let before = out.len();
            out.extend(tops.map(|c| Target {
                class: name(c, 1),
                method: None,
                many: false,
            }));
            if out.len() == before {
                // a class whose tests are all inherited
                out.push(Target {
                    class: id.container.clone(),
                    method: None,
                    many: false,
                });
            }
            continue;
        }
        out.push(match project.source_of(id) {
            Some(c) if c.group => Target {
                class: name(c, c.id.path.len()),
                method: None,
                many: false,
            },
            Some(c) => Target {
                class: name(c, c.id.path.len() - 1),
                method: c.id.path.last().cloned(),
                many: c.many,
            },
            None => Target {
                class: id.container.clone(),
                method: id.path.get(1).cloned(),
                many: false,
            },
        });
    }
    out
}

/// The tests of the source that a selection has; all when it is empty.
pub fn cases<'a>(project: &'a Project, selection: &[CaseId]) -> Vec<&'a Case> {
    let mut out: Vec<&Case> = project
        .cases
        .iter()
        .filter(|c| c.found && !c.group)
        .filter(|c| {
            selection.is_empty()
                || selection.iter().any(|id| {
                    id.container == c.id.container
                        && (c.id.path.starts_with(&id.path)
                            // what a run added is run by what made it
                            || id.path.starts_with(&c.id.path))
                })
        })
        .collect();
    out.sort_by(|a, b| (&a.id.container, a.line).cmp(&(&b.id.container, b.line)));
    out
}

/// The first of `names` in the project's folder or one above it, as the
/// tools there name it.
fn find_up(project: &Project, names: &[&str]) -> Option<String> {
    match &project.remote {
        Some(r) => super::place::ancestors(&r.dir)
            .iter()
            .flat_map(|d| names.iter().map(move |n| super::place::absolute(d, n)))
            .find(|p| r.files.contains(p)),
        None => project
            .dir
            .ancestors()
            .flat_map(|d| names.iter().map(move |n| d.join(n)))
            .find(|p| p.is_file())
            .map(|p| p.display().to_string()),
    }
}

/// The wrapper script of the project for a build tool, else the tool.
fn wrapper(project: &Project, tools: &Tools, script: &str, tool: &str) -> (String, Vec<String>) {
    if cfg!(windows) && project.remote.is_none() {
        let names = [format!("{script}.cmd"), format!("{script}.bat")];
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        return match find_up(project, &names) {
            Some(p) => (p, Vec::new()),
            None => (tools.program(tool), Vec::new()),
        };
    }
    match find_up(project, &[script]) {
        // it may have lost its executable bit
        Some(p) => ("sh".into(), vec![p]),
        None => (tools.program(tool), Vec::new()),
    }
}

/// What to run for `selection` (everything when empty).
pub fn plan(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
) -> Result<Plan, Problem> {
    Ok(match project.framework {
        Framework::Maven => maven(project, selection, covered, tools),
        Framework::Gradle => gradle(project, selection, covered, tools),
        Framework::Dotnet => dotnet(project, selection, covered, tools),
        Framework::CMake => return cmake(project, covered, false, tools),
        Framework::PhpUnit | Framework::Pest => return php(project, selection, covered, tools),
        _ => ruby(project, selection, covered, tools),
    })
}

// ---- Java ------------------------------------------------------------------------

fn maven(project: &Project, selection: &[CaseId], covered: bool, tools: &Tools) -> Plan {
    let (program, mut start) = wrapper(project, tools, "mvnw", "mvn");
    start.push("-B".into());
    let module = !project.module.is_empty();
    if module {
        // from the topmost project, with the modules this one needs
        let up = vec![".."; project.module.split('/').count()].join("/");
        start.extend(["-f".into(), format!("{up}/pom.xml")]);
        start.extend(["-pl".into(), project.module.clone(), "-am".into()]);
    }
    start.extend(strings(&[
        "-Dmaven.test.failure.ignore=true",
        "-Dsurefire.failIfNoSpecifiedTests=false",
        "-DfailIfNoTests=false",
    ]));
    // the modules it needs have tests too, which were not asked for
    let every: Vec<CaseId> = by_containers(project);
    let chosen = if selection.is_empty() && module {
        &every
    } else {
        selection
    };
    let mut names: Vec<String> = Vec::new();
    for t in targets(project, chosen) {
        match (t.method, t.many) {
            (None, _) => names.push(format!("{0},{0}$*", t.class)),
            (Some(m), false) => names.push(format!("{}#{m}", t.class)),
            // JUnit 4 and 5 name the sets of parameters differently
            (Some(m), true) => names.push(format!("{0}#{m}+{m}[*]", t.class)),
        }
    }
    names.dedup();
    let mut runs = chunks(names, tools.max_line());
    if runs.is_empty() {
        runs.push(Vec::new());
    }
    if covered {
        let file = tools.scratch("jacoco.exec");
        start.push(format!("-Djacoco.destFile={file}"));
        start.push(format!("-Djacoco.dataFile={file}"));
    }
    let steps = runs
        .into_iter()
        .map(|run| {
            let mut args = start.clone();
            if !run.is_empty() {
                args.push(format!("-Dtest={}", run.join(",")));
            }
            if covered {
                args.push(format!("{JACOCO}:prepare-agent"));
            }
            args.push("test".into());
            if covered {
                args.push(format!("{JACOCO}:report"));
            }
            Step {
                program: program.clone(),
                args,
                reads: Reads::Report,
                report: Some(Files::new("target/surefire-reports".into(), "TEST-*.xml")),
                ..Default::default()
            }
        })
        .collect();
    let top = if module {
        vec![".."; project.module.split('/').count()].join("/")
    } else {
        ".".into()
    };
    Plan {
        steps,
        coverage: covered.then(|| (Format::Jacoco, Files::new(top, "jacoco.xml"))),
    }
}

/// Every file of tests.
fn by_containers(project: &Project) -> Vec<CaseId> {
    let mut out: Vec<CaseId> = project
        .cases
        .iter()
        .filter(|c| c.found)
        .map(|c| CaseId {
            container: c.id.container.clone(),
            path: Vec::new(),
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn gradle(project: &Project, selection: &[CaseId], covered: bool, tools: &Tools) -> Plan {
    let (program, mut args) = wrapper(project, tools, "gradlew", "gradle");
    args.extend(["-I".into(), tools.scratch("plugin/notepadex.gradle")]);
    args.extend(strings(&[
        // our script listens to the tests, which it does not allow
        "-Dorg.gradle.configuration-cache=false",
        "--console=plain",
        "--continue",
    ]));
    args.push(project.module.clone());
    let mut last = String::new();
    for t in targets(project, selection) {
        let names = match (t.method, t.many) {
            (None, _) => vec![t.class.clone(), format!("{}$*", t.class)],
            (Some(m), false) => vec![format!("{}.{m}", t.class)],
            (Some(m), true) => vec![format!("{}.{m}", t.class), format!("{}.{m}[*]", t.class)],
        };
        let key = names.join(" ");
        if key != last {
            args.extend(names.into_iter().flat_map(|n| ["--tests".to_string(), n]));
            last = key;
        }
    }
    let mut env = vec![(
        "NOTEPADEX_TEST_REPORT".into(),
        tools.scratch("report.jsonl"),
    )];
    if covered {
        args.push("jacocoTestReport".into());
        env.push(("NOTEPADEX_COVERAGE".into(), "1".into()));
    }
    Plan {
        steps: vec![Step {
            program,
            args,
            env,
            reads: Reads::Lines,
            ..Default::default()
        }],
        coverage: covered.then(|| {
            let files = Files::new("build/reports/jacoco".into(), "*.xml");
            (Format::Jacoco, files)
        }),
    }
}

// ---- C# --------------------------------------------------------------------------

/// `--filter` for a selection.
fn dotnet_filter(project: &Project, selection: &[CaseId]) -> Vec<String> {
    let escape = |s: &str| {
        s.chars()
            .flat_map(|c| {
                let special = "\\()&|=!~".contains(c);
                special.then_some('\\').into_iter().chain([c])
            })
            .collect::<String>()
    };
    let mut out: Vec<String> = targets(project, selection)
        .into_iter()
        .map(|t| {
            let class = escape(&t.class);
            match (t.method, t.many) {
                (None, _) => {
                    format!("FullyQualifiedName~{class}.|FullyQualifiedName~{class}+")
                }
                (Some(m), false) => format!("FullyQualifiedName={class}.{m}"),
                // NUnit has the arguments in the name
                (Some(m), true) => {
                    format!("FullyQualifiedName={class}.{m}|FullyQualifiedName~{class}.{m}\\(")
                }
            }
        })
        .collect();
    out.dedup();
    out
}

pub fn dotnet_env() -> Vec<(String, String)> {
    vec![
        ("DOTNET_CLI_UI_LANGUAGE".into(), "en".into()),
        ("DOTNET_NOLOGO".into(), "1".into()),
    ]
}

fn dotnet(project: &Project, selection: &[CaseId], covered: bool, tools: &Tools) -> Plan {
    let out = tools.scratch("results");
    let mut runs = chunks(dotnet_filter(project, selection), tools.max_line());
    if runs.is_empty() {
        runs.push(Vec::new());
    }
    let steps = runs
        .into_iter()
        .map(|run| {
            let mut args = strings(&["test", &project.module, "--logger", "trx"]);
            args.extend(["--results-directory".into(), out.clone()]);
            if !run.is_empty() {
                args.extend(["--filter".into(), run.join("|")]);
            }
            if covered {
                args.extend(["--collect".into(), "XPlat Code Coverage".into()]);
            }
            Step {
                program: tools.program("dotnet"),
                args,
                env: dotnet_env(),
                reads: Reads::Report,
                report: Some(Files::new(out.clone(), "*.trx")),
                ..Default::default()
            }
        })
        .collect();
    Plan {
        steps,
        coverage: covered.then(|| {
            let files = Files::new(out, "coverage.cobertura.xml");
            (Format::Cobertura, files)
        }),
    }
}

/// The command whose tests wait for the debugger.
pub fn dotnet_debug(project: &Project, id: &CaseId, tools: &Tools) -> Step {
    let filter = dotnet_filter(project, std::slice::from_ref(id)).join("|");
    let mut args = strings(&["test", &project.module, "--filter"]);
    args.push(filter);
    let mut env = dotnet_env();
    env.push(("VSTEST_HOST_DEBUG".into(), "1".into()));
    Step {
        program: tools.program("dotnet"),
        args,
        env,
        ..Default::default()
    }
}

// ---- C++ -------------------------------------------------------------------------

/// The folders a build may be in.
const BUILDS: &[&str] = &["build", "out", "_build", "cmake-build-debug", "bin"];

/// The folder CMake built the project in last, from the project's.
fn build_dir(project: &Project, tools: &Tools) -> Option<String> {
    if project.remote.is_some() {
        return tools.found_build();
    }
    let sub = |rel: &str| -> Vec<String> {
        let entries = std::fs::read_dir(project.dir.join(rel));
        let names = entries.into_iter().flatten().flatten();
        let names = names.filter(|e| e.path().is_dir());
        names
            .map(|e| format!("{rel}/{}", e.file_name().to_string_lossy()))
            .collect()
    };
    let own = sub(".").into_iter().filter(|d| d.contains("build"));
    let mut dirs: Vec<String> = BUILDS.iter().map(|d| d.to_string()).collect();
    dirs.extend(own.map(|d| d.trim_start_matches("./").to_string()));
    dirs.extend(["build", "out", "out/build"].iter().flat_map(|d| sub(d)));
    dirs.into_iter()
        // our own, to measure and to debug
        .filter(|d| !d.contains("/notepadex-"))
        .filter_map(|d| {
            let cache = project.dir.join(&d).join("CMakeCache.txt");
            let time = cache.metadata().ok()?.modified().ok()?;
            Some((time, d))
        })
        .max()
        .map(|(_, d)| d)
}

/// Looks for [`build_dir`] on a server, in the project's folder.
pub const FIND_BUILD: &str = "printf '\\nNEX:build=%s\\n' \"$(ls -t build/CMakeCache.txt out/CMakeCache.txt _build/CMakeCache.txt *build*/CMakeCache.txt build/*/CMakeCache.txt out/*/CMakeCache.txt out/build/*/CMakeCache.txt 2>/dev/null | grep -v /notepadex- | head -n 1 | sed 's,/CMakeCache.txt$,,')\"";

/// Configures and builds, and asks CTest for the test programs: what they
/// run comes from [`cmake_steps`].
fn cmake(project: &Project, covered: bool, debugged: bool, tools: &Tools) -> Result<Plan, Problem> {
    let known = build_dir(project, tools);
    let build = known.clone().unwrap_or_else(|| "build".into());
    let cmake = |args: Vec<String>| Step {
        program: tools.program("cmake"),
        args,
        must: true,
        ..Default::default()
    };
    // a folder that was configured is not again: the build does it when it
    // has to, and it may ask the network for the libraries
    let new = |dir: &str| {
        let cache = project.dir.join(dir).join("CMakeCache.txt");
        project.remote.is_some() || !cache.is_file()
    };
    let mut steps = Vec::new();
    let mut dir = build.clone();
    if covered {
        if cfg!(windows) && project.remote.is_none() {
            let cache = project.dir.join(&build).join("CMakeCache.txt");
            let cache = std::fs::read_to_string(cache).unwrap_or_default();
            if cache.contains("cl.exe") {
                return Err(Problem::from(
                    "Coverage of C++ needs GCC or Clang: Visual C++ does not measure it."
                        .to_string(),
                ));
            }
        }
        // a build of its own, kept for the next time
        dir = format!("{build}/notepadex-coverage");
        if new(&dir) {
            steps.push(cmake(strings(&[
                "-S",
                ".",
                "-B",
                &dir,
                "-DCMAKE_BUILD_TYPE=Debug",
                "-DCMAKE_C_FLAGS=--coverage",
                "-DCMAKE_CXX_FLAGS=--coverage",
            ])));
        }
    } else if debugged && known.is_some() && !debuggable(project, &build) {
        dir = format!("{build}/notepadex-debug");
        if new(&dir) {
            steps.push(cmake(strings(&[
                "-S",
                ".",
                "-B",
                &dir,
                "-DCMAKE_BUILD_TYPE=Debug",
            ])));
        }
    } else if known.is_none() {
        steps.push(cmake(strings(&[
            "-S",
            ".",
            "-B",
            &dir,
            "-DCMAKE_BUILD_TYPE=Debug",
        ])));
    }
    steps.push(cmake(strings(&[
        "--build",
        &dir,
        "--config",
        "Debug",
        "--parallel",
    ])));
    steps.push(ctest_list(&dir, tools));
    let out = tools.scratch("coverage.info");
    Ok(Plan {
        steps,
        coverage: covered.then(|| (Format::Lcov, Files::one(&out))),
    })
}

/// Whether a build has what a debugger needs to stop at a line. One on a
/// server is taken to have it.
fn debuggable(project: &Project, build: &str) -> bool {
    if project.remote.is_some() {
        return true;
    }
    let cache = std::fs::read_to_string(project.dir.join(build).join("CMakeCache.txt"));
    let cache = cache.unwrap_or_default();
    let value = |name: &str| {
        let line = cache.lines().find(|l| {
            l.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with([':', '=']))
        });
        line.and_then(|l| l.split_once('=')).map_or("", |(_, v)| v)
    };
    // Visual Studio, Xcode and "Ninja Multi-Config" build "Debug"
    !value("CMAKE_CONFIGURATION_TYPES").is_empty()
        || matches!(value("CMAKE_BUILD_TYPE"), "Debug" | "RelWithDebInfo")
        || value("CMAKE_CXX_FLAGS").contains("-g")
}

/// Reads what CTest runs in a build.
fn ctest_list(dir: &str, tools: &Tools) -> Step {
    Step {
        program: tools.program("ctest"),
        args: strings(&["--test-dir", dir, "-C", "Debug", "--show-only=json-v1"]),
        reads: Reads::CTest,
        quiet: true,
        must: true,
        ..Default::default()
    }
}

/// Gathers the coverage of a build with `--coverage`.
fn gcovr(dir: &str, tools: &Tools) -> Step {
    let mut args = strings(&["-r", ".", "--delete", "--exclude", "(.*/)?_deps/.*"]);
    args.extend(strings(&["--exclude", "(.*/)?CMakeFiles/.*"]));
    args.extend(strings(&["--exclude-directories", ".*/_deps"]));
    args.extend(["--lcov".into(), tools.scratch("coverage.info"), dir.into()]);
    Step {
        program: tools.program("gcovr"),
        args,
        quiet: true,
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cpp {
    Google,
    Catch,
    Doctest,
}

/// A test program of a C++ project.
pub struct Program {
    pub path: String,
    pub kind: Option<Cpp>,
    /// The tests CTest has for it.
    names: Vec<String>,
    pub cwd: Option<String>,
    env: Vec<(String, String)>,
}

/// The programs CTest runs, as it lists them; `help` asks one for its help.
pub fn programs(list: &str, mut help: impl FnMut(&str) -> Option<String>) -> Vec<Program> {
    let mut out: Vec<Program> = Vec::new();
    // a login shell may greet before it
    let list = list.find('{').map_or("", |i| &list[i..]);
    let v: serde_json::Value = serde_json::from_str(list).unwrap_or_default();
    for t in v["tests"].as_array().into_iter().flatten() {
        let words: Vec<&str> = t["command"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str())
            .collect();
        let (Some(program), Some(name)) = (words.first(), t["name"].as_str()) else {
            continue;
        };
        let has = |p: &[&str]| words.iter().any(|w| p.iter().any(|p| w.starts_with(p)));
        let hint = if has(&["--gtest_"]) {
            Some(Cpp::Google)
        } else if has(&["--test-case=", "-tc="]) {
            Some(Cpp::Doctest)
        } else {
            None
        };
        if let Some(p) = out.iter_mut().find(|p| p.path == *program) {
            p.kind = p.kind.or(hint);
            p.names.push(name.to_string());
            continue;
        }
        let property = |key: &str| {
            let all = t["properties"].as_array().into_iter().flatten();
            all.into_iter()
                .find(|p| p["name"] == key)
                .map(|p| p["value"].clone())
        };
        let env = property("ENVIRONMENT").unwrap_or_default();
        out.push(Program {
            path: program.to_string(),
            kind: hint,
            names: vec![name.to_string()],
            cwd: property("WORKING_DIRECTORY").and_then(|v| v.as_str().map(str::to_string)),
            env: env
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str()?.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        });
    }
    for p in out.iter_mut().filter(|p| p.kind.is_none()) {
        let text = help(&p.path).unwrap_or_default();
        p.kind = if text.contains("--gtest_") {
            Some(Cpp::Google)
        } else if text.contains("[doctest]") {
            Some(Cpp::Doctest)
        } else if text.contains("Catch2") || text.contains("Catch v") {
            Some(Cpp::Catch)
        } else {
            None
        };
    }
    out
}

/// The arguments that make a program run the tests of a selection.
fn cpp_filter(kind: Cpp, cases: &[&Case]) -> Vec<String> {
    let escape = |s: &str, special: &str| {
        s.chars()
            .flat_map(|c| special.contains(c).then_some('\\').into_iter().chain([c]))
            .collect::<String>()
    };
    let last = |c: &Case| c.id.path.last().cloned().unwrap_or_default();
    match kind {
        Cpp::Google => {
            let names: Vec<String> = cases
                .iter()
                .filter(|c| c.id.path.len() == 2)
                .map(|c| {
                    let (s, t) = (&c.id.path[0], &c.id.path[1]);
                    if c.many {
                        format!("{s}.{t}/*:*/{s}.{t}/*:{s}/*.{t}:*/{s}/*.{t}")
                    } else {
                        format!("{s}.{t}")
                    }
                })
                .collect();
            let mut out = vec![format!("--gtest_filter={}", names.join(":"))];
            if cases.iter().all(|c| c.ignored) {
                out.push("--gtest_also_run_disabled_tests".into());
            }
            out
        }
        Cpp::Catch => {
            let names: Vec<String> = cases
                .iter()
                .map(|c| {
                    let name = escape(&last(c), "\\,[\"");
                    if c.many {
                        format!("{name} - *")
                    } else {
                        name
                    }
                })
                .collect();
            vec![names.join(",")]
        }
        Cpp::Doctest => {
            let names: Vec<String> = cases
                .iter()
                .map(|c| {
                    let name = escape(&last(c), "\\,");
                    if c.many {
                        format!("{name}<*")
                    } else {
                        name
                    }
                })
                .collect();
            let mut out = vec![format!("-tc={}", names.join(","))];
            if cases.iter().all(|c| c.ignored) {
                out.push("--no-skip".into());
            }
            out
        }
    }
}

/// The tests of a selection that programs of a kind may have: those of a
/// file that is of another kind are left out.
fn cpp_cases<'a>(project: &'a Project, selection: &[CaseId], kind: Cpp) -> Vec<&'a Case> {
    let google = |c: &Case| {
        c.scope.is_empty() && c.id.path.len() == 2 && {
            // a doctest suite is a group of the source, a GoogleTest one is not
            let suite = CaseId {
                container: c.id.container.clone(),
                path: c.id.path[..1].to_vec(),
            };
            project.case(&suite).is_none()
        }
    };
    let mut out = cases(project, selection);
    out.retain(|c| google(c) == (kind == Cpp::Google));
    out
}

/// What runs the tests of a selection, once the programs are known.
/// `dir`: the build.
pub fn cmake_steps(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
    dir: &str,
    programs: &[Program],
) -> Vec<Step> {
    let mut steps = Vec::new();
    for p in programs {
        let Some(kind) = p.kind else { continue };
        let runs: Vec<Vec<&Case>> = if selection.is_empty() {
            vec![Vec::new()]
        } else {
            let all = cpp_cases(project, selection, kind);
            all.chunks(200).map(<[_]>::to_vec).collect()
        };
        for run in runs {
            let out = format!("report-{}.xml", steps.len());
            let file = tools.scratch(&out);
            let mut args = match kind {
                Cpp::Google => vec![
                    format!("--gtest_output=xml:{file}"),
                    "--gtest_color=no".into(),
                ],
                Cpp::Catch => {
                    let mut a = strings(&["-r", "xml", "-d", "yes", "-o"]);
                    a.push(file.clone());
                    a
                }
                Cpp::Doctest => vec!["-r=xml".into(), "-d".into(), format!("-o={file}")],
            };
            if !run.is_empty() {
                args.extend(cpp_filter(kind, &run));
            }
            steps.push(Step {
                program: p.path.clone(),
                args,
                env: p.env.clone(),
                cwd: p.cwd.clone(),
                reads: Reads::Report,
                report: Some(Files::one(&file)),
                ..Default::default()
            });
        }
    }
    // programs of no known tool passed or failed as a whole
    let plain = |n: &&String| {
        selection.is_empty()
            || selection
                .iter()
                .any(|s| s.container == CTEST && s.path.first().is_none_or(|first| first == *n))
    };
    let names: Vec<String> = programs
        .iter()
        .filter(|p| p.kind.is_none())
        .flat_map(|p| p.names.iter().filter(plain))
        .map(|n| title_pattern_exact(n).replace("\\/", "/"))
        .collect();
    if !names.is_empty() {
        let file = tools.scratch("ctest.xml");
        let mut args = strings(&["--test-dir", dir, "-C", "Debug", "--output-on-failure"]);
        args.extend(["-R".into(), format!("^({})$", names.join("|"))]);
        args.extend(["--output-junit".into(), file.clone()]);
        steps.push(Step {
            program: tools.program("ctest"),
            args,
            reads: Reads::Report,
            report: Some(Files::one(&file)),
            ..Default::default()
        });
    }
    if covered {
        steps.push(gcovr(dir, tools));
    }
    steps
}

/// The steps that build a project and list its programs, and the
/// arguments that make one list its tests.
pub fn cmake_debug(project: &Project, tools: &Tools) -> Result<Vec<Step>, Problem> {
    cmake(project, false, true, tools).map(|p| p.steps)
}

/// Lists the tests of a program.
pub fn cpp_list(kind: Cpp) -> &'static [&'static str] {
    match kind {
        Cpp::Google => &["--gtest_list_tests"],
        Cpp::Catch => &["--list-tests"],
        Cpp::Doctest => &["--list-test-cases", "--no-colors"],
    }
}

/// Whether a program's list of its tests has `case`, and the arguments
/// that run it, not caught by the tool where it fails.
pub fn cpp_debug(project: &Project, id: &CaseId, kind: Cpp, list: &str) -> Option<Vec<String>> {
    let chosen = cpp_cases(project, std::slice::from_ref(id), kind);
    let case = chosen.first()?;
    let name = case.id.path.last()?;
    let mut suite = "";
    let found = list.lines().any(|l| {
        if kind != Cpp::Google {
            return l.trim().starts_with(name.as_str());
        }
        if !l.starts_with(' ') {
            suite = l.split(['.', ' ']).next().unwrap_or("");
            return false;
        }
        let test = l.trim().split(['/', ' ']).next().unwrap_or("");
        test == name && suite.split('/').any(|s| s == case.id.path[0])
    });
    found.then(|| cpp_filter(kind, &chosen))
}

// ---- PHP -------------------------------------------------------------------------

fn php_script(project: &Project) -> Result<String, Problem> {
    let script = match project.framework {
        Framework::Pest => "vendor/pestphp/pest/bin/pest",
        _ => "vendor/phpunit/phpunit/phpunit",
    };
    if project.remote.is_none() && !project.dir.join(script).is_file() {
        return Err(Problem {
            text: format!(
                "{} is not installed in {}.",
                project.framework.name(),
                crate::remote::shown(&project.dir)
            ),
            fix: Some(Fix::Command(
                "Install Packages".into(),
                "composer install".into(),
            )),
        });
    }
    Ok(script.into())
}

/// The names Pest gives a file and a test in it.
pub fn pest_name(path: &[String]) -> String {
    let (last, groups) = match path.split_last() {
        Some((l, g)) => (l.as_str(), g),
        None => ("", path),
    };
    let groups: String = groups.iter().map(|g| format!("`{g}` \u{2192} ")).collect();
    format!("{groups}{last}")
}

/// Whether a test is a method of a class, not one of Pest's functions.
fn in_class(c: &Case) -> bool {
    let stem = Path::new(&c.id.container).file_stem();
    stem.is_some_and(|s| c.id.path.first().is_some_and(|p| *p == s.to_string_lossy()))
        && (c.group || c.id.path.len() == 2)
}

/// The tests of a selection as regular expressions of their full names.
fn php_names(project: &Project, selection: &[CaseId]) -> Vec<String> {
    let mut out = Vec::new();
    for c in cases(project, selection) {
        let name = if project.framework == Framework::Pest && !in_class(c) {
            // the class Pest makes of a file: tests/Feature/a-b.php
            let file = c.id.container.trim_end_matches(".php");
            let mut class: String = file
                .chars()
                .skip(1)
                .map(|ch| match ch {
                    '/' => "\\\\".to_string(),
                    ch if ch.is_alphanumeric() || ch == '_' => ch.to_string(),
                    _ => ".?".to_string(),
                })
                .collect();
            class.insert(0, '.');
            format!("{class}::{}", title_pattern_exact(&pest_name(&c.id.path)))
        } else {
            let (method, class) = match c.id.path.split_last() {
                Some(p) => p,
                None => continue,
            };
            let class = class_name(project.framework, &c.scope, class);
            format!("{}::{method}", title_pattern_exact(&class))
        };
        out.push(name);
    }
    out.dedup();
    out
}

fn php_filter(names: &[String]) -> String {
    format!("/^({})( with data set .*)?$/", names.join("|"))
}

fn php_args(project: &Project, selection: &[CaseId]) -> Vec<String> {
    // without a settings file it has to be told where the tests are
    let config = ["phpunit.xml", "phpunit.xml.dist", "phpunit.dist.xml"];
    let has = |n: &&str| match &project.remote {
        Some(r) => r.has(n),
        None => project.dir.join(n).is_file(),
    };
    if config.iter().any(has) {
        return Vec::new();
    }
    let chosen: Vec<&str> = by_container(selection).into_keys().collect();
    if let [one] = chosen.as_slice() {
        return vec![one.to_string()];
    }
    let first = project.cases.iter().find(|c| c.found);
    let dir = first.and_then(|c| c.id.container.split_once('/'));
    vec![dir.map_or(".", |(d, _)| d).to_string()]
}

fn php(
    project: &Project,
    selection: &[CaseId],
    covered: bool,
    tools: &Tools,
) -> Result<Plan, Problem> {
    let script = php_script(project)?;
    let runs = if selection.is_empty() {
        vec![Vec::new()]
    } else {
        chunks(php_names(project, selection), tools.max_line().min(20_000))
    };
    let mut steps = Vec::new();
    for (i, run) in runs.into_iter().enumerate() {
        let file = tools.scratch(&format!("report-{i}.xml"));
        let mut args = vec![script.clone(), "--colors=never".into()];
        args.extend(["--log-junit".into(), file.clone()]);
        if !run.is_empty() {
            args.extend(["--filter".into(), php_filter(&run)]);
        }
        let mut env = Vec::new();
        if covered {
            let out = tools.scratch(&format!("coverage-{i}.xml"));
            args.extend(["--coverage-cobertura".into(), out]);
            env.push(("XDEBUG_MODE".into(), "coverage".into()));
        }
        args.extend(php_args(project, selection));
        steps.push(Step {
            program: tools.program("php"),
            args,
            env,
            reads: Reads::Report,
            report: Some(Files::one(&file)),
            ..Default::default()
        });
    }
    Ok(Plan {
        steps,
        coverage: covered.then(|| {
            let files = Files::new(tools.scratch(""), "coverage-*.xml");
            (Format::Cobertura, files)
        }),
    })
}

/// PHPUnit's script and arguments for one test.
pub fn php_debug(project: &Project, id: &CaseId) -> Result<(String, Vec<String>), Problem> {
    let selection = std::slice::from_ref(id);
    let mut args = vec!["--colors=never".into(), "--filter".into()];
    args.push(php_filter(&php_names(project, selection)));
    args.extend(php_args(project, selection));
    Ok((php_script(project)?, args))
}

// ---- Ruby ------------------------------------------------------------------------

/// Ruby's arguments before the name of a program of a gem.
fn bundled(project: &Project) -> Vec<String> {
    match find_up(project, &["Gemfile"]) {
        Some(_) => strings(&["-S", "bundle", "exec"]),
        None => Vec::new(),
    }
}

/// `-n` of Minitest for some tests.
fn minitest_pattern(project: &Project, cases: &[&Case]) -> String {
    let names: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let (name, class) = c.id.path.split_last()?;
            let class = class_name(project.framework, &c.scope, class);
            let name = if c.many {
                super::model::title_pattern(&ruby_template(name))
            } else {
                title_pattern_exact(name)
            };
            // `test "adds up"` is test_adds_up, `it "adds up"` is
            // test_0001_adds up
            let name = name.replace(' ', "[ _]");
            Some(format!(
                "{}#(test_)?(\\d+_)?{name}",
                title_pattern_exact(&class)
            ))
        })
        .collect();
    format!("/^({})$/", names.join("|"))
}

/// A title of Ruby with its `#{...}` as JavaScript writes it.
fn ruby_template(s: &str) -> String {
    s.replace("#{", "${")
}

/// What Ruby is to be given for some tests, after the options of the tool.
fn ruby_selection(project: &Project, selection: &[CaseId], max: usize) -> Vec<Vec<String>> {
    let chosen = by_container(selection);
    if project.framework == Framework::RSpec {
        // `spec/a_spec.rb:12`: the line an example begins on
        let mut names = Vec::new();
        for (file, ids) in &chosen {
            let lines: Vec<String> = ids
                .iter()
                .filter_map(|id| project.source_of(id))
                .map(|c| format!(":{}", c.line + 1))
                .collect();
            names.push(format!("{file}{}", lines.concat()));
        }
        let mut runs = chunks(names, max);
        if runs.is_empty() {
            runs.push(Vec::new());
        }
        return runs;
    }
    let every = by_containers(project);
    if selection.is_empty() || chosen.values().any(|ids| ids.is_empty()) {
        let files = if selection.is_empty() {
            every.into_iter().map(|c| c.container).collect()
        } else {
            chosen.keys().map(|c| c.to_string()).collect()
        };
        return chunks(files, max);
    }
    let cases = cases(project, selection);
    cases
        .chunks(150)
        .map(|some| {
            let mut args: Vec<String> = some.iter().map(|c| c.id.container.clone()).collect();
            args.dedup();
            args.extend(["--".into(), "-n".into(), minitest_pattern(project, some)]);
            args
        })
        .collect()
}

fn ruby_tool(project: &Project, tools: &Tools) -> Vec<String> {
    let plugin = tools.scratch("plugin/notepadex_tests.rb");
    let mut args = bundled(project);
    if project.framework == Framework::RSpec {
        if args.is_empty() {
            args.push("-S".into());
        }
        args.extend(strings(&["rspec", "-r"]));
        args.push(plugin);
        args.extend(strings(&["--no-color", "-f", "progress"]));
        args.extend(strings(&["-f", "NotepadexFormatter"]));
    } else {
        if !args.is_empty() {
            args.push("ruby".into());
        }
        args.extend(strings(&["-Ilib", "-Itest", "-Ispec"]));
        args.push(plugin);
    }
    args
}

fn ruby(project: &Project, selection: &[CaseId], covered: bool, tools: &Tools) -> Plan {
    let mut env = vec![(
        "NOTEPADEX_TEST_REPORT".into(),
        tools.scratch("report.jsonl"),
    )];
    if covered {
        env.push(("NOTEPADEX_COVERAGE".into(), tools.scratch("")));
    }
    let steps = ruby_selection(project, selection, tools.max_line())
        .into_iter()
        .map(|run| {
            let mut args = ruby_tool(project, tools);
            args.extend(run);
            Step {
                program: tools.program("ruby"),
                args,
                env: env.clone(),
                reads: Reads::Lines,
                ..Default::default()
            }
        })
        .collect();
    Plan {
        steps,
        coverage: covered.then(|| {
            let files = Files::new(tools.scratch(""), "coverage-*.json");
            (Format::Ruby, files)
        }),
    }
}

/// The command that runs one test in Ruby's debugger, which waits for a
/// connection on `port`; its first argument asks for the version only.
pub fn ruby_debug(project: &Project, id: &CaseId, port: u16) -> (Vec<String>, Vec<String>) {
    let mut start = bundled(project);
    if start.is_empty() {
        start.push("-S".into());
    }
    start.push("rdbg".into());
    let mut args = start.clone();
    args.extend(["--open".into(), "--host".into(), "127.0.0.1".into()]);
    args.extend(["--port".into(), port.to_string(), "-c".into(), "--".into()]);
    args.extend(strings(match (project.framework, start.len() > 2) {
        (Framework::RSpec, true) => &["bundle", "exec", "rspec"],
        (Framework::RSpec, false) => &["rspec"],
        (_, true) => &["bundle", "exec", "ruby", "-Ilib", "-Itest", "-Ispec"],
        (_, false) => &["ruby", "-Ilib", "-Itest", "-Ispec"],
    }));
    let selection = std::slice::from_ref(id);
    let run = ruby_selection(project, selection, 20_000).remove(0);
    // without our plugin, Ruby runs the file itself
    args.extend(run.into_iter().filter(|a| a != "--"));
    start.push("--version".into());
    (args, start)
}
