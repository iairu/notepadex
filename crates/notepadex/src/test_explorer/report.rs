//! Reads what the test tools say while they run: the lines of `cargo
//! test`, the JSON events of `go test -json`, the JSON report of Jest and
//! Vitest, and what our pytest plugin (`pytest_plugin.py`) writes.

use super::model::{slashes, CaseId, Outcome};
use super::Status;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a tool said about one test; an empty path is about the file or
/// package itself (it did not compile, or could not be imported).
pub type Report = (CaseId, Outcome);

/// The text of a line without ANSI colours.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.trim_end_matches(['\r', '\n']).chars();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if it.next() == Some('[') {
            for c in it.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// A failure's place, with the text its line has now.
fn place(file: PathBuf, line: usize) -> Option<(PathBuf, usize, String)> {
    let line = line.checked_sub(1)?;
    let text = std::fs::read_to_string(&file).ok()?;
    let text = text.lines().nth(line)?.to_string();
    Some((file, line, text))
}

/// The first `file:line` of `text` that is a file of the project itself.
fn first_place(dir: &Path, text: &str) -> Option<(PathBuf, usize, String)> {
    let real = dir.canonicalize().ok();
    text.split([' ', '\n', '(', ')'])
        .filter(|w| !w.contains("node_modules"))
        .find_map(|w| {
            let w = w.trim_start_matches("file://");
            let mut parts = w.rsplitn(3, ':');
            let _column = parts.next()?.parse::<usize>().ok()?;
            let line = parts.next()?.parse().ok()?;
            let file = PathBuf::from(parts.next()?);
            let file = match real.as_ref().and_then(|r| file.strip_prefix(r).ok()) {
                Some(rel) => dir.join(rel),
                None => dir.join(file),
            };
            file.starts_with(dir).then(|| place(file, line)).flatten()
        })
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

// ---- cargo test ------------------------------------------------------------

/// Reads the output of `cargo test` as it comes.
#[derive(Default)]
pub struct Cargo {
    dir: PathBuf,
    container: String,
    /// `test a ... ` came without its result: the test prints in between
    /// (with one test thread).
    waiting: Option<String>,
    /// The failure being read (`---- a::b stdout ----`), and its lines.
    failure: Option<(String, String)>,
}

impl Cargo {
    pub fn new(dir: &Path) -> Cargo {
        Cargo {
            dir: dir.to_path_buf(),
            ..Default::default()
        }
    }

    fn id(&self, name: &str) -> CaseId {
        let name = name.trim_end_matches(" - should panic");
        CaseId {
            container: self.container.clone(),
            path: if self.container == "doc" {
                vec![name.to_string()]
            } else {
                name.split("::").map(str::to_string).collect()
            },
        }
    }

    fn result(&self, name: &str, word: &str) -> Option<Report> {
        let status = match word.split([',', ' ']).next()? {
            "ok" => Status::Passed,
            "FAILED" => Status::Failed,
            "ignored" => Status::Skipped,
            _ => return None,
        };
        let message = match (status, word.split_once(", ")) {
            (Status::Skipped, Some((_, why))) => why.to_string(),
            _ => String::new(),
        };
        Some((
            self.id(name),
            Outcome {
                status,
                message,
                ..Default::default()
            },
        ))
    }

    fn end_failure(&mut self) -> Option<Report> {
        let (name, text) = self.failure.take()?;
        let text = text.trim_end().to_string();
        // thread 'a::b' (12) panicked at src/lib.rs:36:9:
        let panic = text.lines().position(|l| l.contains(" panicked at "));
        let at = panic
            .and_then(|i| text.lines().nth(i))
            .and_then(|l| l.split(" panicked at ").nth(1))
            .and_then(|p| {
                let mut p = p.trim_end_matches(':').rsplitn(3, ':');
                let (_, line) = (p.next()?, p.next()?.parse().ok()?);
                let file = p.next()?;
                // relative to the workspace, which may be above the crate
                self.dir
                    .ancestors()
                    .map(|d| d.join(file))
                    .find(|f| f.is_file())
                    .and_then(|f| place(f, line))
            });
        let message = match panic {
            Some(i) => {
                let after: Vec<&str> = text.lines().skip(i + 1).take(3).map(str::trim).collect();
                if after.get(1).is_some_and(|l| l.starts_with("left:")) {
                    after.join(", ")
                } else {
                    after.first().unwrap_or(&"").to_string()
                }
            }
            None => first_line(&text),
        };
        Some((
            self.id(&name),
            Outcome {
                status: Status::Failed,
                message,
                output: text,
                at,
                ..Default::default()
            },
        ))
    }

    /// Takes a line of output.
    pub fn line(&mut self, line: &str) -> Vec<Report> {
        let t = line.trim_start();
        let mut target = None;
        if t.len() < line.len() {
            if let Some(r) = t.strip_prefix("Running ") {
                let file = r.split(" (").next().unwrap_or(r).replace('\\', "/");
                let file = file.trim_start_matches("unittests ").to_string();
                let own = ["src/bin/", "tests/", "examples/", "benches/"];
                target = Some(if own.iter().any(|p| file.starts_with(p)) {
                    file
                } else {
                    "src".to_string()
                });
            } else if t.starts_with("Doc-tests ") {
                target = Some("doc".into());
            }
        }
        if let Some(target) = target {
            let done = self.end_failure();
            self.container = target;
            self.waiting = None;
            return done.into_iter().collect();
        }
        if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|l| l.strip_suffix(" ----"))
        {
            let done = self.end_failure();
            let name = name.trim_end_matches(" stdout").to_string();
            self.failure = Some((name, String::new()));
            return done.into_iter().collect();
        }
        if self.failure.is_some() && (line == "failures:" || line.starts_with("test result: ")) {
            return self.end_failure().into_iter().collect();
        }
        if let Some((_, text)) = &mut self.failure {
            text.push_str(line);
            text.push('\n');
            return Vec::new();
        }
        if let Some((name, word)) = line
            .strip_prefix("test ")
            .and_then(|l| l.split_once(" ... "))
        {
            let r = self.result(name, word);
            self.waiting = r.is_none().then(|| name.to_string());
            return r.into_iter().collect();
        }
        if let Some(name) = self.waiting.clone() {
            if let Some(r) = self.result(&name, line) {
                self.waiting = None;
                return vec![r];
            }
        }
        Vec::new()
    }

    pub fn end(&mut self) -> Vec<Report> {
        self.end_failure().into_iter().collect()
    }
}

// ---- go test -json -----------------------------------------------------------

/// Reads the events of `go test -json`. [`Go::line`] also gives the text
/// to show for each.
pub struct Go {
    dir: PathBuf,
    module: String,
    output: HashMap<(String, String), String>,
    /// What the compiler said, by package.
    build: HashMap<String, String>,
}

impl Go {
    pub fn new(dir: &Path, module: &str) -> Go {
        Go {
            dir: dir.to_path_buf(),
            module: module.to_string(),
            output: HashMap::new(),
            build: HashMap::new(),
        }
    }

    pub fn line(&mut self, line: &str) -> (Option<String>, Vec<Report>) {
        let Some(v) = line
            .starts_with('{')
            .then(|| serde_json::from_str::<Value>(line).ok())
            .flatten()
        else {
            return (Some(line.to_string()), Vec::new());
        };
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let (action, package, test) = (s("Action"), s("Package"), s("Test"));
        let container = package
            .strip_prefix(&self.module)
            .map(|r| r.trim_start_matches('/'))
            .filter(|r| !r.is_empty())
            .unwrap_or(".")
            .to_string();
        match action.as_str() {
            "output" | "build-output" => {
                let text = s("Output");
                if action == "build-output" {
                    // "a/pkg [a/pkg.test]"
                    let of = s("ImportPath");
                    let of = of.split(' ').next().unwrap_or("").to_string();
                    self.build.entry(of).or_default().push_str(&text);
                } else {
                    let frame = ["=== RUN", "=== PAUSE", "=== CONT", "=== NAME"];
                    if !frame.iter().any(|f| text.starts_with(f)) {
                        self.output
                            .entry((package, test))
                            .or_default()
                            .push_str(&text);
                    }
                }
                (Some(plain(&text)), Vec::new())
            }
            "run" => {
                let id = CaseId {
                    container,
                    path: test.split('/').map(str::to_string).collect(),
                };
                let running = Outcome {
                    status: Status::Running,
                    ..Default::default()
                };
                (None, vec![(id, running)])
            }
            "pass" | "fail" | "skip" => {
                let output = self
                    .output
                    .remove(&(package.clone(), test.clone()))
                    .unwrap_or_default();
                if test.is_empty() {
                    // the package: only when it did not compile, or ended
                    // without a word about its tests
                    let build = self.build.remove(&package).unwrap_or_default();
                    if action != "fail" || (build.is_empty() && !output.contains("panic:")) {
                        return (None, Vec::new());
                    }
                    let output = format!("{build}{output}");
                    let id = CaseId {
                        container,
                        path: Vec::new(),
                    };
                    let message = output
                        .lines()
                        .find(|l| !l.starts_with('#') && !l.trim().is_empty())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    return (
                        None,
                        vec![(
                            id,
                            Outcome {
                                status: Status::Failed,
                                message,
                                output,
                                ..Default::default()
                            },
                        )],
                    );
                }
                let status = match action.as_str() {
                    "pass" => Status::Passed,
                    "fail" => Status::Failed,
                    _ => Status::Skipped,
                };
                // `    calc_test.go:18: got 4, want 5`
                let said = output.lines().find_map(|l| {
                    let l = l.trim_start();
                    let (file, rest) = l.split_once(".go:")?;
                    let (line, message) = rest.split_once(": ")?;
                    let line = line.parse::<usize>().ok()?;
                    (!file.contains(' ')).then(|| (format!("{file}.go"), line, message.to_string()))
                });
                let (message, at) = match said {
                    Some((file, line, message)) => {
                        let file = self.dir.join(&container).join(file);
                        let at = (status == Status::Failed)
                            .then(|| place(file, line))
                            .flatten();
                        (message, at)
                    }
                    None => Default::default(),
                };
                let id = CaseId {
                    container,
                    path: test.split('/').map(str::to_string).collect(),
                };
                let outcome = Outcome {
                    status,
                    seconds: v["Elapsed"].as_f64(),
                    message,
                    output: output.trim_end().to_string(),
                    at,
                };
                (None, vec![(id, outcome)])
            }
            _ => (None, Vec::new()),
        }
    }
}

// ---- Jest and Vitest -----------------------------------------------------------

/// `path` relative to `dir`, with `/`.
fn relative(dir: &Path, path: &str) -> String {
    let p = Path::new(path);
    let real = dir.canonicalize().ok();
    let rel = p
        .strip_prefix(dir)
        .ok()
        .or_else(|| real.as_ref().and_then(|r| p.strip_prefix(r).ok()))
        // Vitest writes C:/x for C:\x
        .map(slashes)
        .or_else(|| {
            let d = dir.to_string_lossy().replace('\\', "/");
            Some(path.strip_prefix(&d)?.trim_start_matches('/').to_string())
        });
    rel.unwrap_or_else(|| path.replace('\\', "/"))
}

/// The JSON report of Jest, which Vitest writes too.
pub fn javascript(text: &str, dir: &Path) -> Vec<Report> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for file in v["testResults"].as_array().into_iter().flatten() {
        let container = relative(dir, file["name"].as_str().unwrap_or(""));
        let tests = file["assertionResults"].as_array();
        if tests.is_none_or(|t| t.is_empty()) && file["status"] == "failed" {
            // it could not be read
            let output = plain_text(file["message"].as_str().unwrap_or(""));
            out.push((
                CaseId {
                    container,
                    path: Vec::new(),
                },
                Outcome {
                    status: Status::Failed,
                    message: first_line(&output),
                    at: first_place(dir, &output),
                    output,
                    ..Default::default()
                },
            ));
            continue;
        }
        for t in tests.into_iter().flatten() {
            let mut path: Vec<String> = t["ancestorTitles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_string))
                .collect();
            path.push(t["title"].as_str().unwrap_or("").to_string());
            let status = match t["status"].as_str() {
                Some("passed") => Status::Passed,
                Some("failed") => Status::Failed,
                // left out by the name asked for
                Some("pending" | "skipped" | "todo" | "disabled") => Status::Skipped,
                _ => continue,
            };
            let output = t["failureMessages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(plain_text)
                .collect::<Vec<_>>()
                .join("\n\n");
            out.push((
                CaseId {
                    container: container.clone(),
                    path,
                },
                Outcome {
                    status,
                    seconds: t["duration"].as_f64().map(|ms| ms / 1000.0),
                    message: js_message(&output),
                    at: first_place(dir, &output),
                    output: without_internals(&output),
                },
            ));
        }
    }
    out
}

fn plain_text(s: &str) -> String {
    s.lines().map(plain).collect::<Vec<_>>().join("\n")
}

/// The stack without the frames of the test tool itself.
fn without_internals(text: &str) -> String {
    text.lines()
        .filter(|l| {
            let frame = l.trim_start().starts_with("at ");
            !(frame
                && (l.contains("node_modules") || l.contains("node:") || l.contains("<anonymous>")))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `Expected: "big", Received: "small"`, or the first line.
fn js_message(text: &str) -> String {
    let said: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("Expected") || l.starts_with("Received"))
        .collect();
    let first = first_line(text);
    if said.len() == 2 && first.contains("expect(") {
        return said.join(", ");
    }
    for error in ["AssertionError: ", "Error: "] {
        if let Some(m) = first.strip_prefix(error) {
            return m.split(" // Object.is").next().unwrap_or(m).to_string();
        }
    }
    first
}

// ---- pytest ------------------------------------------------------------------

/// A line our pytest plugin wrote.
pub fn pytest(line: &str, dir: &Path) -> Option<Report> {
    let v: Value = serde_json::from_str(line).ok()?;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let node = s("node");
    // a parameter may hold "::" itself
    let (names, parameters) = match node.find('[') {
        Some(i) => (&node[..i], Some(node[i..].to_string())),
        None => (node.as_str(), None),
    };
    let mut path: Vec<String> = names.split("::").skip(1).map(str::to_string).collect();
    path.extend(parameters.filter(|_| names.contains("::")));
    let container = relative(dir, &s("file"));
    let status = match s("outcome").as_str() {
        "start" => Status::Running,
        "passed" => Status::Passed,
        "skipped" => Status::Skipped,
        _ => Status::Failed,
    };
    let at = (status == Status::Failed)
        .then(|| {
            let line = v["line"].as_u64()? as usize;
            let path = s("path");
            place(dir.join(relative(dir, &path)), line)
        })
        .flatten();
    Some((
        CaseId { container, path },
        Outcome {
            status,
            seconds: v["seconds"].as_f64(),
            message: first_line(&s("message")),
            output: s("output"),
            at,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::super::model::tests::id;
    use super::*;

    fn brief(r: &[Report]) -> Vec<String> {
        r.iter()
            .map(|(id, o)| {
                format!(
                    "{}|{} {:?} {}",
                    id.container,
                    id.path.join("/"),
                    o.status,
                    o.message
                )
                .trim_end()
                .to_string()
            })
            .collect()
    }

    #[test]
    fn cargo_output() {
        let text = "   Compiling shapes v0.1.0 (/tmp/rs)
     Running unittests src/lib.rs (target/debug/deps/shapes-6eb3)

running 5 tests
test tests::multiplies ... ok
test tests::slow ... ignored, takes long
test tests::names_a_square ... FAILED
test tests::panics - should panic ... ok
test tests::talks ... hello
ok

failures:

---- tests::names_a_square stdout ----
checking a square

thread 'tests::names_a_square' (10182) panicked at src/lib.rs:36:9:
assertion `left == right` failed
  left: \"square\"
 right: \"rectangle\"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    tests::names_a_square

test result: FAILED. 3 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

     Running tests\\api.rs (target\\debug\\deps\\api-272c.exe)
test works ... ok
   Doc-tests shapes
test src/lib.rs - area (line 6) ... ok
";
        let mut c = Cargo::new(Path::new("/none"));
        let mut all = Vec::new();
        for l in text.lines() {
            all.extend(c.line(l));
        }
        all.extend(c.end());
        assert_eq!(
            brief(&all),
            [
                "src|tests/multiplies Passed",
                "src|tests/slow Skipped takes long",
                "src|tests/names_a_square Failed",
                "src|tests/panics Passed",
                "src|tests/talks Passed",
                "src|tests/names_a_square Failed assertion `left == right` failed, left: \"square\", right: \"rectangle\"",
                "tests/api.rs|works Passed",
                "doc|src/lib.rs - area (line 6) Passed",
            ]
        );
        assert!(all[5].1.output.starts_with("checking a square"));
    }

    #[test]
    fn go_events() {
        let mut g = Go::new(Path::new("/none"), "example.com/calc");
        let mut all = Vec::new();
        let mut shown = Vec::new();
        for l in [
            r#"{"Action":"run","Package":"example.com/calc/a","Test":"TestT/two_words"}"#,
            r#"{"Action":"output","Package":"example.com/calc/a","Test":"TestT/two_words","Output":"=== RUN   TestT/two_words\n"}"#,
            r#"{"Action":"output","Package":"example.com/calc/a","Test":"TestT/two_words","Output":"    a_test.go:18: got 4, want 5\n"}"#,
            r#"{"Action":"fail","Package":"example.com/calc/a","Test":"TestT/two_words","Elapsed":0.25}"#,
            r#"{"Action":"fail","Package":"example.com/calc/a","Elapsed":0.3}"#,
            r##"{"ImportPath":"example.com/calc [example.com/calc.test]","Action":"build-output","Output":"# example.com/calc\n"}"##,
            r#"{"ImportPath":"example.com/calc [example.com/calc.test]","Action":"build-output","Output":"./b.go:3:1: syntax error\n"}"#,
            r#"{"Action":"fail","Package":"example.com/calc","Elapsed":0}"#,
            "go: warning",
        ] {
            let (text, r) = g.line(l);
            shown.extend(text);
            all.extend(r);
        }
        assert_eq!(
            brief(&all),
            [
                "a|TestT/two_words Running",
                "a|TestT/two_words Failed got 4, want 5",
                ".| Failed ./b.go:3:1: syntax error",
            ]
        );
        assert_eq!(all[1].1.seconds, Some(0.25));
        assert_eq!(shown.last().unwrap(), "go: warning");
    }

    #[test]
    fn jest_report() {
        let text = r#"{"testResults": [
          {"name": "/p/src/a.test.js", "status": "failed", "message": "", "assertionResults": [
            {"ancestorTitles": ["cart"], "title": "adds", "status": "passed", "duration": 5, "failureMessages": []},
            {"ancestorTitles": [], "title": "b", "status": "failed", "failureMessages":
              ["Error: \u001b[2mexpect(\u001b[22mreceived).toBe(expected)\n\nExpected: \"big\"\nReceived: \"small\"\n    at Object.toBe (/p/src/a.test.js:11:24)\n    at run (/p/node_modules/jest/x.js:1:1)"]}
          ]},
          {"name": "/p/b.test.js", "status": "failed", "message": "SyntaxError: x", "assertionResults": []}
        ]}"#;
        let r = javascript(text, Path::new("/p"));
        assert_eq!(
            brief(&r),
            [
                "src/a.test.js|cart/adds Passed",
                "src/a.test.js|b Failed Expected: \"big\", Received: \"small\"",
                "b.test.js| Failed SyntaxError: x",
            ]
        );
        assert_eq!(r[0].1.seconds, Some(0.005));
        assert!(!r[1].1.output.contains("node_modules"));
    }

    #[test]
    fn pytest_plugin_lines() {
        let l = r#"{"node": "tests/test_a.py::TestC::test_b[x::y]", "file": "/p/tests/test_a.py", "outcome": "failed", "seconds": 0.5, "message": "assert 1 == 2", "output": "E"}"#;
        let (i, o) = pytest(l, Path::new("/p")).unwrap();
        assert_eq!(i, id("tests/test_a.py", &["TestC", "test_b", "[x::y]"]));
        assert_eq!(
            (o.status, o.message.as_str()),
            (Status::Failed, "assert 1 == 2")
        );
        // a file that could not be imported
        let l = r#"{"node": "test_a.py", "file": "/p/test_a.py", "outcome": "error", "message": "ImportError"}"#;
        let (i, _) = pytest(l, Path::new("/p")).unwrap();
        assert_eq!(i, id("test_a.py", &[]));
    }
}
