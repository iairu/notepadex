//! Reads the reports of the test tools of Java, C#, C++, PHP and Ruby:
//! XML files, and what our scripts in Gradle and Ruby write.

use super::languages::{class_name, CTEST};
use super::model::{CaseId, Framework, Outcome, Project};
use super::place::Place;
use super::report::{first_line, place, Report};
use super::Status;
use roxmltree::Node;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The tests of a project by the names the tools give them.
pub struct Names<'a> {
    project: &'a Project,
    of: &'a Place,
    /// The full name of a class: its file and its names there.
    classes: HashMap<String, (String, Vec<String>)>,
    /// A class and a method.
    methods: HashMap<(String, String), CaseId>,
}

impl<'a> Names<'a> {
    pub fn new(project: &'a Project, of: &'a Place) -> Names<'a> {
        let mut classes = HashMap::new();
        let mut methods = HashMap::new();
        for c in project.cases.iter().filter(|c| c.found) {
            let full = |path: &[String]| class_name(project.framework, &c.scope, path);
            if c.group {
                classes
                    .entry(full(&c.id.path))
                    .or_insert_with(|| (c.id.container.clone(), c.id.path.clone()));
            } else if let Some((name, class)) = c.id.path.split_last() {
                methods.insert((full(class), name.clone()), c.id.clone());
            }
        }
        Names {
            project,
            of,
            classes,
            methods,
        }
    }

    /// Test `method` of `class`; `set` is its parameters, when it has some.
    fn method(&self, class: &str, method: &str, set: &str) -> CaseId {
        let mut id = match self.methods.get(&(class.to_string(), method.to_string())) {
            Some(id) => id.clone(),
            None => match self.classes.get(class) {
                Some((container, path)) => CaseId {
                    container: container.clone(),
                    path: path.iter().cloned().chain([method.to_string()]).collect(),
                },
                // its class has no tests of its own, or is made elsewhere
                None => CaseId {
                    container: class.to_string(),
                    path: vec![
                        class.rsplit(['.', '\\', ':']).next().unwrap_or("").into(),
                        method.to_string(),
                    ],
                },
            },
        };
        if !set.is_empty() {
            id.path.push(set.to_string());
        }
        id
    }

    /// The test on a line (1-based) of a file; `made` is its name there
    /// when the line makes several. Else the test the tool calls `path`.
    fn at_line(
        &self,
        container: String,
        line: Option<usize>,
        path: Vec<String>,
        made: &str,
    ) -> CaseId {
        let id = CaseId { container, path };
        if self.project.case(&id).is_some_and(|c| c.found && !c.many) {
            return id;
        }
        let line = line.and_then(|l| l.checked_sub(1));
        let here = self.project.cases.iter().find(|c| {
            c.found && !c.group && c.id.container == id.container && Some(c.line) == line
        });
        let Some(c) = here else {
            return id;
        };
        let mut found = c.id.clone();
        if c.many {
            // the parts that are not as in the source
            let shown = if made.is_empty() {
                let parts = id.path.iter().filter(|p| !c.id.path.contains(p));
                parts.cloned().collect::<Vec<_>>().join(" \u{203A} ")
            } else {
                made.to_string()
            };
            if !shown.is_empty() {
                found.path.push(shown);
            }
        }
        found
    }

    /// The file of a class, by its full name.
    fn file_of(&self, class: &str) -> Option<PathBuf> {
        let class = class.split('$').next().unwrap_or(class);
        let (container, _) = self.classes.get(class)?;
        Some(self.of.file(container))
    }
}

/// The XML documents of a report: there may be several in a row.
fn documents<'t>(texts: &'t [(String, String)]) -> Vec<roxmltree::Document<'t>> {
    texts.iter().filter_map(|(_, t)| parse_xml(t)).collect()
}

/// An XML text, which may have a byte order mark and a DTD.
pub fn parse_xml(text: &str) -> Option<roxmltree::Document<'_>> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let text = text.trim_start_matches('\u{feff}').trim_start();
    roxmltree::Document::parse_with_options(text, options).ok()
}

fn kids<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.tag_name().name() == name)
}

fn text_of(n: Node) -> String {
    n.descendants()
        .filter(|d| d.is_text())
        .filter_map(|d| d.text())
        .collect::<String>()
        .trim()
        .to_string()
}

/// The reports of a step, by the tool of the project.
pub fn read(texts: &[(String, String)], project: &Project, of: &Place, build: &str) -> Vec<Report> {
    let names = Names::new(project, of);
    let mut out = Vec::new();
    for d in documents(texts) {
        let root = d.root_element();
        match project.framework {
            Framework::Dotnet => trx(root, &names, &mut out),
            Framework::PhpUnit | Framework::Pest => php(root, &names, &mut out),
            Framework::CMake => match root.tag_name().name() {
                "doctest" | "Catch2TestRun" | "Catch" => {
                    catch(root, &names, build, &mut out);
                }
                "testsuites" => google(root, &names, build, &mut out),
                _ => ctest(root, &mut out),
            },
            _ => surefire(root, &names, &mut out),
        }
    }
    out
}

// ---- Java --------------------------------------------------------------------------

/// `adds(int, int)[1]`, `adds()`, `adds[0](1, 2)`: the method and the
/// parameters' number.
fn java_name(name: &str) -> (&str, &str) {
    let end = name.find(['(', '[', '{', ' ']).unwrap_or(name.len());
    let (method, rest) = name.split_at(end);
    let set = rest.find('[').map_or("", |i| &rest[i..]);
    // a test named by a sentence
    if method.is_empty() {
        return (name, "");
    }
    (method, set)
}

/// The first place of a stack trace that is in a test or a class of the
/// project.
fn java_place(trace: &str, names: &Names) -> Option<(PathBuf, usize, String)> {
    static FRAME: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy_regex::Regex::new(r"^\s*at (?:\S*/)?([\w.$]+)\.[\w$<>]+\([\w$]+\.\w+:(\d+)\)")
            .expect("a valid pattern")
    });
    trace.lines().find_map(|l| {
        let c = FRAME.captures(l).ok()??;
        let file = names.file_of(c.get(1)?.as_str())?;
        place(names.of, file, c.get(2)?.as_str().parse().ok()?)
    })
}

/// A stack trace without the frames of Java and of the tools.
fn java_trace(trace: &str) -> String {
    const TOOLS: &[&str] = &[
        "org.junit.",
        "junit.",
        "org.testng.",
        "org.gradle.",
        "org.apache.maven.",
        "java.base/",
        "java.lang.reflect.",
        "jdk.internal.",
        "sun.reflect.",
        "worker.org.gradle.",
        "jdk.proxy",
    ];
    trace
        .lines()
        .filter(|l| {
            let Some(frame) = l.trim_start().strip_prefix("at ") else {
                return true;
            };
            let frame = frame.trim_start_matches("app//");
            !TOOLS.iter().any(|t| frame.starts_with(t))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn with_printed(output: String, printed: &str) -> String {
    let printed = printed.trim_end();
    match (output.is_empty(), printed.is_empty()) {
        (_, true) => output,
        (true, false) => printed.to_string(),
        _ => format!("{output}\n\n--- output ---\n{printed}"),
    }
}

fn java_outcome(
    status: Status,
    seconds: Option<f64>,
    message: &str,
    trace: &str,
    printed: &str,
    names: &Names,
) -> Outcome {
    let failed = status == Status::Failed;
    let message = if message.is_empty() { trace } else { message };
    Outcome {
        status,
        seconds,
        message: first_line(message),
        output: with_printed(java_trace(trace), printed),
        at: failed.then(|| java_place(trace, names)).flatten(),
    }
}

/// The `TEST-*.xml` files of Maven.
fn surefire(root: Node, names: &Names, out: &mut Vec<Report>) {
    for t in root
        .descendants()
        .filter(|n| n.tag_name().name() == "testcase")
    {
        let get = |a: &str| t.attribute(a).unwrap_or("");
        let failure = kids(t, "failure").chain(kids(t, "error")).next();
        let skipped = kids(t, "skipped").next();
        let status = match (failure, skipped) {
            (Some(_), _) => Status::Failed,
            (_, Some(_)) => Status::Skipped,
            _ => Status::Passed,
        };
        let about = failure.or(skipped);
        let printed: Vec<String> = kids(t, "system-out")
            .chain(kids(t, "system-err"))
            .map(text_of)
            .collect();
        let (method, set) = java_name(get("name"));
        out.push((
            names.method(get("classname"), method, set),
            java_outcome(
                status,
                get("time").replace(',', "").parse().ok(),
                about.and_then(|a| a.attribute("message")).unwrap_or(""),
                &failure.map(text_of).unwrap_or_default(),
                &printed.join("\n"),
                names,
            ),
        ));
    }
}

/// A line our script in Gradle wrote.
pub fn gradle(line: &str, names: &Names) -> Option<Report> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v[k].as_str().unwrap_or("");
    let (method, set) = java_name(s("name"));
    let status = match s("outcome") {
        "start" => Status::Running,
        "SUCCESS" => Status::Passed,
        "SKIPPED" => Status::Skipped,
        _ => Status::Failed,
    };
    Some((
        names.method(s("class"), method, set),
        java_outcome(
            status,
            v["seconds"].as_f64(),
            s("message"),
            s("output"),
            s("printed"),
            names,
        ),
    ))
}

// ---- C# ----------------------------------------------------------------------------

/// `in /p/A.cs:line 6` of a stack trace.
fn dotnet_place(trace: &str, of: &Place) -> Option<(PathBuf, usize, String)> {
    trace.lines().find_map(|l| {
        let (file, line) = l.rsplit_once(":line ")?;
        let file = of.file(file.split_once(" in ")?.1);
        let own = file.starts_with(of.dir());
        own.then(|| place(of, file, line.trim().parse().ok()?))
            .flatten()
    })
}

/// `00:00:01.2500000`
fn clock(s: &str) -> Option<f64> {
    s.split(':')
        .try_fold(0.0, |sum, p| Some(sum * 60.0 + p.parse::<f64>().ok()?))
}

/// The `.trx` files of `dotnet test`.
fn trx(root: Node, names: &Names, out: &mut Vec<Report>) {
    // a test's id: its class and method
    let methods: HashMap<&str, (&str, &str)> = root
        .descendants()
        .filter(|n| n.tag_name().name() == "UnitTest")
        .filter_map(|n| {
            let m = kids(n, "TestMethod").next()?;
            Some((
                n.attribute("id")?,
                (m.attribute("className")?, m.attribute("name")?),
            ))
        })
        .collect();
    for r in root
        .descendants()
        .filter(|n| n.tag_name().name() == "UnitTestResult")
    {
        let Some((class, method)) = r.attribute("testId").and_then(|i| methods.get(i)) else {
            continue;
        };
        // NUnit's fixtures with arguments: A.B(1)
        let class = class.split(['(', ',']).next().unwrap_or(class);
        let method = method.split('(').next().unwrap_or(method).trim();
        // xUnit 3 gives the class with it
        let method = method.rsplit('.').next().unwrap_or(method);
        let shown = r.attribute("testName").unwrap_or("");
        let set = shown.find('(').map_or("", |i| &shown[i..]);
        let status = match r.attribute("outcome").unwrap_or("") {
            "Passed" => Status::Passed,
            "NotExecuted" | "Inconclusive" | "NotRunnable" => Status::Skipped,
            _ => Status::Failed,
        };
        let part = |name: &str| {
            r.descendants()
                .find(|n| n.tag_name().name() == name)
                .map(text_of)
                .unwrap_or_default()
        };
        let (message, trace) = (part("Message"), part("StackTrace"));
        let own: Vec<&str> = trace
            .lines()
            .filter(|l| !l.trim_start().starts_with("at System."))
            .collect();
        let output = [message.as_str(), &own.join("\n")]
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n\n");
        out.push((
            names.method(class, method, set),
            Outcome {
                status,
                seconds: r.attribute("duration").and_then(clock),
                message: xunit_message(&message),
                output: with_printed(output, &part("StdOut")),
                at: (status == Status::Failed)
                    .then(|| dotnet_place(&trace, names.of))
                    .flatten(),
            },
        ));
    }
}

/// `Expected: 4, Actual: 3`, or the first line.
fn xunit_message(text: &str) -> String {
    let said: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| {
            ["Expected:", "Actual:", "But was:"]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .collect();
    if said.len() == 2 {
        said.join(", ")
    } else {
        first_line(text)
    }
}

// ---- PHP ---------------------------------------------------------------------------

/// The first `/p/a.php:12` (Pest: `at a.php:12`) of the project's own.
fn php_place(text: &str, of: &Place) -> Option<(PathBuf, usize, String)> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let (file, line) = l.strip_prefix("at ").unwrap_or(l).rsplit_once(':')?;
        let file = of.file(file);
        let own =
            file.starts_with(of.dir()) && !file.components().any(|c| c.as_os_str() == "vendor");
        own.then(|| place(of, file, line.parse().ok()?)).flatten()
    })
}

/// A method's name as Pest writes it, to compare: `testAddsUp` is "Adds
/// up".
fn plain_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
    let s = s.to_lowercase();
    s.strip_prefix("test").map(str::to_string).unwrap_or(s)
}

/// The JUnit file of PHPUnit and Pest.
fn php(root: Node, names: &Names, out: &mut Vec<Report>) {
    for t in root
        .descendants()
        .filter(|n| n.tag_name().name() == "testcase")
    {
        let get = |a: &str| t.attribute(a).unwrap_or("");
        let whole = get("name");
        let (name, set) = match whole.split_once(" with data set ") {
            Some((n, s)) => (n, s),
            None => (whole, ""),
        };
        let class = get("class");
        // one of Pest's functions: "tests/ATest.php::it adds"
        let file = get("file").split_once("::").map(|(f, _)| f);
        let own = names.classes.contains_key(class);
        let id = match file.filter(|f| f.ends_with(".php") && !own) {
            Some(f) => {
                let mut path: Vec<String> = name
                    .split(" \u{2192} ")
                    .map(|p| p.trim_matches('`').to_string())
                    .collect();
                path.extend((!set.is_empty()).then(|| set.to_string()));
                CaseId {
                    container: names.of.relative(f),
                    path,
                }
            }
            None => {
                let known = names.methods.keys().filter(|(c, _)| c == class);
                let exact = names
                    .methods
                    .contains_key(&(class.to_string(), name.to_string()));
                let same = known
                    .map(|(_, m)| m.as_str())
                    .find(|m| !exact && plain_name(m) == plain_name(name));
                names.method(class, same.unwrap_or(name), set)
            }
        };
        let failure = kids(t, "failure").chain(kids(t, "error")).next();
        let status = match (failure, kids(t, "skipped").next()) {
            (Some(_), _) => Status::Failed,
            (_, Some(_)) => Status::Skipped,
            _ => Status::Passed,
        };
        // it begins with the test's own name, Pest without a line's end
        let text = failure.map(text_of).unwrap_or_default();
        let full = format!("{class}::{whole}");
        let text = text
            .strip_prefix(&full)
            .or_else(|| text.strip_prefix(whole))
            .unwrap_or(&text)
            .trim()
            .to_string();
        let printed = kids(t, "system-out")
            .map(text_of)
            .next()
            .unwrap_or_default();
        out.push((
            id,
            Outcome {
                status,
                seconds: get("time").parse().ok(),
                message: first_line(&text),
                at: php_place(&text, names.of),
                output: with_printed(text, &printed),
            },
        ));
    }
}

// ---- C++ ---------------------------------------------------------------------------

/// The path of a source file from the project's folder. Compilers have
/// it as they were given it, which may be from the build's folder.
fn cpp_file(file: &str, of: &Place, build: &str) -> String {
    let file = file.replace('\\', "/");
    if file.starts_with('/') || Path::new(&file).is_absolute() || file.get(1..2) == Some(":") {
        return of.relative(&file).replace('\\', "/");
    }
    let mut parts: Vec<&str> = build.split('/').filter(|p| !p.is_empty()).collect();
    for p in file.split('/') {
        match p {
            "" | "." => {}
            ".." if !parts.is_empty() => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// GoogleTest's XML.
fn google(root: Node, names: &Names, build: &str, out: &mut Vec<Report>) {
    for t in root
        .descendants()
        .filter(|n| n.tag_name().name() == "testcase")
    {
        let get = |a: &str| t.attribute(a).unwrap_or("");
        let suite = get("classname");
        let (name, number) = match get("name").split_once('/') {
            Some((n, i)) => (n, i),
            None => (get("name"), ""),
        };
        // `Some/Suite` of TEST_P, `Suite/0` of TYPED_TEST
        let known = |s: &str| {
            let named = |c: &&super::model::Case| c.id.path.len() == 2 && c.id.path[0] == s;
            names.project.cases.iter().find(named)
        };
        let own = suite.split('/').find(|s| known(s).is_some());
        let own = own.unwrap_or(suite);
        let rest: Vec<&str> = suite.split('/').filter(|s| *s != own).collect();
        let made = match t.attribute("type_param") {
            Some(ty) => ty.to_string(),
            None => rest
                .into_iter()
                .chain((!number.is_empty()).then_some(number))
                .collect::<Vec<_>>()
                .join("/"),
        };
        let container = match t.attribute("file") {
            Some(f) => cpp_file(f, names.of, build),
            None => {
                let named = |c: &&super::model::Case| {
                    c.found && c.id.path.len() == 2 && c.id.path[0] == own && c.id.path[1] == name
                };
                let found = names.project.cases.iter().find(named);
                found.map_or_else(|| own.to_string(), |c| c.id.container.clone())
            }
        };
        let mut id = names.at_line(
            container,
            get("line").parse().ok(),
            vec![own.to_string(), name.to_string()],
            &made,
        );
        if t.attribute("file").is_none() && !made.is_empty() {
            id.path.push(made);
        }
        let failures: Vec<String> = kids(t, "failure")
            .map(|f| {
                f.attribute("message")
                    .map_or_else(|| text_of(f), str::to_string)
            })
            .collect();
        let skipped = kids(t, "skipped").next();
        let status = if !failures.is_empty() {
            Status::Failed
        } else if skipped.is_some() || get("status") == "notrun" {
            Status::Skipped
        } else {
            Status::Passed
        };
        // `/p/a.cpp:4`, then what was expected
        let first = failures.first().map(String::as_str).unwrap_or("");
        let (at, said) = first.split_once('\n').unwrap_or((first, ""));
        let at = at
            .rsplit_once(':')
            .and_then(|(f, l)| Some((f, l.trim().parse().ok()?)))
            .and_then(|(f, l)| place(names.of, names.of.file(&cpp_file(f, names.of, build)), l));
        let message = match status {
            Status::Skipped => skipped.map(text_of).unwrap_or_default(),
            _ => said.to_string(),
        };
        let lines: Vec<&str> = message.lines().map(str::trim).collect();
        out.push((
            id,
            Outcome {
                status,
                seconds: get("time").parse().ok(),
                message: match (status, lines.as_slice()) {
                    (Status::Skipped, l) => l.last().unwrap_or(&"").to_string(),
                    (_, [head, rest @ ..]) if head.ends_with("values:") => {
                        format!("{head} {}", rest.join(", "))
                    }
                    (_, l) => l.first().unwrap_or(&"").to_string(),
                },
                output: failures.join("\n\n"),
                at,
            },
        ));
    }
}

/// The XML of Catch2 and doctest, which are much alike.
fn catch(root: Node, names: &Names, build: &str, out: &mut Vec<Report>) {
    for t in root
        .descendants()
        .filter(|n| n.tag_name().name() == "TestCase")
    {
        let get = |a: &str| t.attribute(a).unwrap_or("");
        let container = cpp_file(get("filename"), names.of, build);
        let suite = t
            .parent()
            .filter(|p| p.tag_name().name() == "TestSuite")
            .and_then(|p| p.attribute("name"));
        let name = get("name");
        let path: Vec<String> = suite
            .into_iter()
            .chain([name])
            .map(str::to_string)
            .collect();
        // `sum - int` of Catch2, `sum<int>` of doctest
        let made = name
            .rsplit_once(" - ")
            .map(|(_, t)| t)
            .or_else(|| Some(name.split_once('<')?.1.trim_end_matches('>')))
            .unwrap_or("");
        let id = names.at_line(container, get("line").parse().ok(), path, made);
        let result = kids(t, "OverallResult")
            .chain(kids(t, "OverallResultsAsserts"))
            .next();
        let of_result = |a: &str| result.and_then(|r| r.attribute(a)).unwrap_or("");
        let skips = of_result("skips").parse::<usize>().unwrap_or(0) > 0;
        let good = of_result("success") == "true" || of_result("test_case_success") == "true";
        let status = if get("skipped") == "true" || (good && skips) {
            Status::Skipped
        } else if good {
            Status::Passed
        } else {
            Status::Failed
        };
        let mut said = Vec::new();
        let mut at = None;
        for e in t.descendants() {
            let kind = e.tag_name().name();
            let bad = match kind {
                "Expression" => e.attribute("success") == Some("false"),
                "Exception" | "FatalErrorCondition" | "Failure" | "Message" | "Skip" => e
                    .parent()
                    .is_none_or(|p| p.tag_name().name() != "Expression"),
                _ => false,
            };
            if !bad {
                continue;
            }
            let part = |n: &'static str| kids(e, n).next().map(text_of).unwrap_or_default();
            let mut text = if kind == "Expression" {
                let what = e.attribute("type").unwrap_or("");
                let (before, after) = (part("Original"), part("Expanded"));
                if before == after || after.is_empty() {
                    format!("{what}( {before} )")
                } else {
                    format!("{what}( {before} ): {after}")
                }
            } else {
                text_of(e)
            };
            if kind == "Expression" && !part("Exception").is_empty() {
                text.push_str(&format!(": {}", part("Exception")));
            }
            let file = e.attribute("filename");
            let line = e.attribute("line").and_then(|l| l.parse::<usize>().ok());
            if let (Some(f), Some(l)) = (file, line) {
                let rel = cpp_file(f, names.of, build);
                if at.is_none() && status == Status::Failed {
                    at = place(names.of, names.of.file(&rel), l);
                }
                // the sections it is in
                let mut within: Vec<&str> = e
                    .ancestors()
                    .filter(|a| matches!(a.tag_name().name(), "Section" | "SubCase"))
                    .filter_map(|a| a.attribute("name"))
                    .collect();
                within.reverse();
                let within = if within.is_empty() {
                    String::new()
                } else {
                    format!("In {}\n", within.join(" / "))
                };
                said.push((text.clone(), format!("{within}{rel}:{l}\n{text}")));
            } else {
                said.push((text.clone(), text));
            }
        }
        let seconds = Some(of_result("durationInSeconds"))
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| of_result("duration"));
        let all: Vec<String> = said.iter().map(|(_, whole)| whole.clone()).collect();
        out.push((
            id,
            Outcome {
                status,
                seconds: seconds.parse().ok(),
                message: said.first().map(|(m, _)| first_line(m)).unwrap_or_default(),
                output: all.join("\n\n"),
                at,
            },
        ));
    }
}

/// CTest's own JUnit file, for programs that use none of the tools.
fn ctest(root: Node, out: &mut Vec<Report>) {
    for t in root
        .descendants()
        .filter(|n| n.tag_name().name() == "testcase")
    {
        let get = |a: &str| t.attribute(a).unwrap_or("");
        let failure = kids(t, "failure").next();
        let status = match get("status") {
            "fail" => Status::Failed,
            "notrun" | "disabled" => Status::Skipped,
            _ if failure.is_some() => Status::Failed,
            _ => Status::Passed,
        };
        out.push((
            CaseId {
                container: CTEST.into(),
                path: vec![get("name").to_string()],
            },
            Outcome {
                status,
                seconds: get("time").parse().ok(),
                message: failure
                    .and_then(|f| f.attribute("message"))
                    .filter(|m| !m.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| match status {
                        Status::Failed => "The program did not end with 0".into(),
                        _ => String::new(),
                    }),
                output: kids(t, "system-out")
                    .map(text_of)
                    .next()
                    .unwrap_or_default(),
                at: None,
            },
        ));
    }
}

// ---- Ruby --------------------------------------------------------------------------

/// A line our script in RSpec or Minitest wrote.
pub fn ruby(line: &str, names: &Names) -> Option<Report> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v[k].as_str().unwrap_or("");
    let container = names.of.relative(s("file"));
    let line = v["line"].as_u64().map(|l| l as usize);
    let id = if let Some(path) = v["path"].as_array() {
        let path = path.iter().filter_map(Value::as_str);
        names.at_line(container, line, path.map(str::to_string).collect(), "")
    } else {
        // `test_adds`, or `test_0001_adds up` of a `describe`
        let (class, name) = (s("class"), s("name"));
        let method = (class.to_string(), name.to_string());
        match names.methods.get(&method) {
            Some(id) => id.clone(),
            None => {
                let bare = name.trim_start_matches("test_");
                let bare = bare
                    .split_once('_')
                    .filter(|(n, _)| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
                    .map_or(bare, |(_, rest)| rest);
                let path = class.split("::").chain([bare]).map(str::to_string);
                names.at_line(container, line, path.collect(), bare)
            }
        }
    };
    let status = match s("outcome") {
        "start" => Status::Running,
        "passed" => Status::Passed,
        "pending" | "skipped" => Status::Skipped,
        _ => Status::Failed,
    };
    let message = s("message");
    let lines: Vec<&str> = message.lines().map(str::trim).collect();
    let part = |p: &[&str]| {
        lines
            .iter()
            .find(|l| p.iter().any(|p| l.to_lowercase().starts_with(p)))
            .copied()
    };
    let short = match (part(&["expected:"]), part(&["actual:", "got:"])) {
        (Some(want), Some(got)) => format!("{want}, {got}"),
        _ => first_line(message),
    };
    let at = v["failed_at"]
        .as_u64()
        .and_then(|l| place(names.of, names.of.file(s("failed_in")), l as usize));
    Some((
        id,
        Outcome {
            status,
            seconds: v["seconds"].as_f64(),
            message: short,
            output: s("output").to_string(),
            at,
        },
    ))
}
