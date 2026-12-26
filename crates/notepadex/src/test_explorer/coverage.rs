//! Code coverage: what LCOV files (cargo-llvm-cov, Jest, Vitest), Go's
//! cover profiles, coverage.py's JSON, JaCoCo's and Cobertura's XML and
//! Ruby's counts say about each line.

use super::place::Place;
use super::LineCoverage;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

pub type Lines = BTreeMap<usize, LineCoverage>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Lcov,
    GoProfile,
    CoveragePy,
    /// Maven and Gradle.
    Jacoco,
    /// dotnet and PHPUnit.
    Cobertura,
    /// What our script in RSpec and Minitest writes.
    Ruby,
}

/// The coverage of a file, and the lines it had then: the lines that are
/// still there keep their marks while the file is edited.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileCoverage {
    pub lines: Lines,
    pub text: Vec<u64>,
}

impl FileCoverage {
    pub fn covered(&self) -> usize {
        self.lines.values().filter(|l| l.hits > 0).count()
    }
}

/// A line's text as a number, without its line ending.
pub fn hash_lines(text: &str) -> Vec<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    text.split('\n')
        .map(|l| {
            let mut h = DefaultHasher::new();
            l.trim_end_matches('\r').hash(&mut h);
            h.finish()
        })
        .collect()
}

/// Where the lines of a text are now that it was edited: those before and
/// after what was changed are still there.
pub fn moved(old: &[u64], now: &[u64]) -> impl Fn(usize) -> Option<usize> {
    let short = old.len().min(now.len());
    let before = (0..short).take_while(|&i| old[i] == now[i]).count();
    let after = (0..short - before)
        .take_while(|&i| old[old.len() - 1 - i] == now[now.len() - 1 - i])
        .count();
    let (old, now) = (old.len(), now.len());
    move |l| {
        if l < before {
            Some(l)
        } else if l + after >= old && l < old {
            Some(l + now - old)
        } else {
            None
        }
    }
}

/// The coverage of `file` on the lines of the text it has now.
pub fn on_lines(file: &FileCoverage, now: &[u64]) -> Lines {
    if file.text.is_empty() {
        return file.lines.clone();
    }
    let at = moved(&file.text, now);
    let lines = file.lines.iter();
    lines.filter_map(|(&l, &c)| Some((at(l)?, c))).collect()
}

/// `name`: the report's own path.
fn parse(
    format: Format,
    name: &str,
    text: &str,
    of: &Place,
    module: &str,
) -> HashMap<PathBuf, Lines> {
    match format {
        Format::Lcov => lcov(text, of),
        Format::GoProfile => go_profile(text, of, module),
        Format::CoveragePy => coverage_py(text, of),
        Format::Jacoco => jacoco(name, text, of),
        Format::Cobertura => cobertura(text, of),
        Format::Ruby => ruby(text, of),
    }
}

fn lcov(text: &str, of: &Place) -> HashMap<PathBuf, Lines> {
    let mut out: HashMap<PathBuf, Lines> = HashMap::new();
    let mut file: Option<PathBuf> = None;
    // line: branches taken and not taken
    let mut branches: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let end = |file: &mut Option<PathBuf>,
               branches: &mut BTreeMap<usize, (usize, usize)>,
               out: &mut HashMap<PathBuf, Lines>| {
        let marks = std::mem::take(branches);
        let Some(lines) = file.take().and_then(|f| out.get_mut(&f)) else {
            return;
        };
        for (l, (taken, not)) in marks {
            if let Some(c) = lines.get_mut(&l) {
                c.partial = taken > 0 && not > 0;
            }
        }
    };
    for line in text.lines() {
        if let Some(f) = line.strip_prefix("SF:") {
            let f = of.file(f);
            out.entry(f.clone()).or_default();
            file = Some(f);
        } else if line == "end_of_record" {
            end(&mut file, &mut branches, &mut out);
        } else if let Some((l, rest)) = line.strip_prefix("DA:").and_then(|r| r.split_once(',')) {
            let hits = rest.split(',').next().unwrap_or("0");
            // some tools write counts such as 1e10
            let hits = hits
                .parse()
                .unwrap_or(hits.parse::<f64>().unwrap_or(0.0) as u64);
            let line = l.parse::<usize>().ok().and_then(|l| l.checked_sub(1));
            if let (Some(l), Some(lines)) = (line, file.as_ref().and_then(|f| out.get_mut(f))) {
                let c = lines.entry(l).or_default();
                c.hits = c.hits.saturating_add(hits);
            }
        } else if let Some(r) = line.strip_prefix("BRDA:") {
            let p: Vec<&str> = r.split(',').collect();
            if let (Some(Ok(l)), Some(taken)) = (p.first().map(|l| l.parse::<usize>()), p.last()) {
                let b = branches.entry(l.saturating_sub(1)).or_default();
                if matches!(*taken, "-" | "0") {
                    b.1 += 1;
                } else {
                    b.0 += 1;
                }
            }
        }
    }
    end(&mut file, &mut branches, &mut out);
    out
}

/// `example.com/calc/calc.go:4.2,5.1 1 3`: a block from line 4 column 2
/// up to line 5 column 1, 1 statement, run 3 times.
fn go_profile(text: &str, of: &Place, module: &str) -> HashMap<PathBuf, Lines> {
    // the same block comes from each package that was tested
    let mut blocks: BTreeMap<(String, [usize; 4]), u64> = BTreeMap::new();
    for line in text.lines() {
        let Some((file, rest)) = line.rsplit_once(':') else {
            continue;
        };
        let mut words = rest.split(' ');
        let (Some(range), Some(_), Some(count)) = (words.next(), words.next(), words.next()) else {
            continue; // "mode: set"
        };
        let n: Vec<usize> = range
            .split([',', '.'])
            .filter_map(|n| n.parse().ok())
            .collect();
        let (Ok(n), Ok(count)) = (<[usize; 4]>::try_from(n), count.parse::<u64>()) else {
            continue;
        };
        let known = blocks.entry((file.to_string(), n)).or_default();
        *known = known.saturating_add(count);
    }
    let mut out: HashMap<PathBuf, Lines> = HashMap::new();
    let mut missed: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for ((file, [from, _, to, column]), count) in blocks {
        let rel = file
            .strip_prefix(module)
            .map(|r| r.trim_start_matches('/'))
            .unwrap_or(&file);
        let path = of.file(rel);
        let last = if column <= 1 && to > from { to - 1 } else { to };
        let lines = out.entry(path.clone()).or_default();
        for l in from.max(1)..=last {
            let c = lines.entry(l - 1).or_default();
            c.hits = c.hits.max(count);
            if count == 0 {
                missed.entry(path.clone()).or_default().push(l - 1);
            }
        }
    }
    // a line with blocks that ran and blocks that did not
    for (path, lines) in missed {
        for l in lines {
            if let Some(c) = out.get_mut(&path).and_then(|f| f.get_mut(&l)) {
                c.partial = c.hits > 0;
            }
        }
    }
    out
}

fn coverage_py(text: &str, of: &Place) -> HashMap<PathBuf, Lines> {
    let mut out = HashMap::new();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return out;
    };
    for (file, f) in v["files"].as_object().into_iter().flatten() {
        let mut lines = Lines::new();
        let mut add = |key: &str, hits: u64| {
            for l in f[key].as_array().into_iter().flatten() {
                if let Some(l) = l.as_u64().and_then(|l| l.checked_sub(1)) {
                    lines.entry(l as usize).or_default().hits = hits;
                }
            }
        };
        add("missing_lines", 0);
        add("executed_lines", 1);
        for b in f["missing_branches"].as_array().into_iter().flatten() {
            let from = b[0].as_u64().and_then(|l| l.checked_sub(1));
            if let Some(c) = from.and_then(|l| lines.get_mut(&(l as usize))) {
                c.partial = c.hits > 0;
            }
        }
        out.insert(of.file(file), lines);
    }
    out
}

/// JaCoCo names a file by its package: it is looked for in the source
/// folders of the project whose report this is. Those that are not there
/// are left out by [`load`].
fn jacoco(name: &str, text: &str, of: &Place) -> HashMap<PathBuf, Lines> {
    const SOURCES: &[&str] = &[
        "src/main/java",
        "src/main/kotlin",
        "src/main/groovy",
        "src/main/scala",
        "src",
    ];
    let mut out = HashMap::new();
    let Some(d) = super::xml::parse_xml(text) else {
        return out;
    };
    let name = name.replace('\\', "/");
    let module = ["target/site/", "build/reports/"]
        .iter()
        .find_map(|p| name.rfind(p).map(|i| name[..i].trim_end_matches('/')))
        .unwrap_or("");
    let packages = d.descendants().filter(|n| n.has_tag_name("package"));
    for file in packages.flat_map(|p| p.children().filter(|n| n.has_tag_name("sourcefile"))) {
        let package = file.parent().and_then(|p| p.attribute("name"));
        let own = file.attribute("name").unwrap_or("");
        let number = |n: &roxmltree::Node, a: &str| -> u64 {
            n.attribute(a).and_then(|v| v.parse().ok()).unwrap_or(0)
        };
        let lines: Lines = file
            .children()
            .filter(|n| n.has_tag_name("line"))
            .filter_map(|n| {
                let line = (number(&n, "nr") as usize).checked_sub(1)?;
                let hits = u64::from(number(&n, "ci") > 0);
                let partial = hits > 0 && number(&n, "mb") > 0;
                Some((line, LineCoverage { hits, partial }))
            })
            .collect();
        for s in SOURCES {
            let parts = [module, s, package.unwrap_or(""), own];
            let parts: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
            out.insert(of.file(&parts.join("/")), lines.clone());
        }
    }
    out
}

/// Files are named from one of the source folders the report lists.
fn cobertura(text: &str, of: &Place) -> HashMap<PathBuf, Lines> {
    let mut out: HashMap<PathBuf, Lines> = HashMap::new();
    let Some(d) = super::xml::parse_xml(text) else {
        return out;
    };
    let sources: Vec<&str> = d
        .descendants()
        .filter(|n| n.has_tag_name("source"))
        .filter_map(|n| n.text())
        .filter(|t| !t.trim().is_empty())
        // coverlet: "/" alone, the rest is in the file's name
        .map(|t| t.trim().trim_end_matches(['/', '\\']))
        .collect();
    for class in d.descendants().filter(|n| n.has_tag_name("class")) {
        let Some(name) = class.attribute("filename") else {
            continue;
        };
        let mut files = vec![of.file(name)];
        files.extend(sources.iter().map(|s| of.file(&format!("{s}/{name}"))));
        files.dedup();
        // the lines of the class, not again those of its methods
        let lines = class.children().filter(|n| n.has_tag_name("lines"));
        for l in lines
            .flat_map(|n| n.children())
            .filter(|n| n.has_tag_name("line"))
        {
            let number = l.attribute("number").and_then(|n| n.parse::<usize>().ok());
            let Some(line) = number.and_then(|n| n.checked_sub(1)) else {
                continue;
            };
            let hits: u64 = l
                .attribute("hits")
                .and_then(|h| h.parse().ok())
                .unwrap_or(0);
            let part = l
                .attribute("condition-coverage")
                .is_some_and(|c| !c.starts_with("100"));
            for f in &files {
                let c = out.entry(f.clone()).or_default().entry(line).or_default();
                c.hits = c.hits.max(hits);
                c.partial |= part && hits > 0;
            }
        }
    }
    out
}

fn ruby(text: &str, of: &Place) -> HashMap<PathBuf, Lines> {
    let mut out = HashMap::new();
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    for (file, found) in v.as_object().into_iter().flatten() {
        let mut lines = Lines::new();
        for (i, hits) in found["lines"].as_array().into_iter().flatten().enumerate() {
            if let Some(hits) = hits.as_u64() {
                lines.insert(
                    i,
                    LineCoverage {
                        hits,
                        partial: false,
                    },
                );
            }
        }
        for l in found["partial"].as_array().into_iter().flatten() {
            let line = l.as_u64().and_then(|l| (l as usize).checked_sub(1));
            if let Some(c) = line.and_then(|l| lines.get_mut(&l)) {
                c.partial = c.hits > 0;
            }
        }
        out.insert(of.file(file), lines);
    }
    out
}

/// Reads the texts of coverage files, by their paths, and the files they
/// are about. Files that are gone are left out.
pub fn load(
    format: Format,
    texts: &[(String, String)],
    of: &Place,
    module: &str,
) -> Result<HashMap<PathBuf, FileCoverage>, String> {
    let mut found: HashMap<PathBuf, Lines> = HashMap::new();
    for (name, text) in texts {
        for (file, lines) in parse(format, name, text, of, module) {
            let all = found.entry(file).or_default();
            for (l, new) in lines {
                let c = all.entry(l).or_insert(LineCoverage {
                    hits: 0,
                    partial: new.partial,
                });
                // a run may have taken the branches another left out
                c.partial = (c.partial || c.hits == 0) && (new.partial || new.hits == 0);
                c.hits = c.hits.saturating_add(new.hits);
                c.partial &= c.hits > 0;
            }
        }
    }
    found.retain(|_, lines| !lines.is_empty());
    of.read_ahead(found.keys())?;
    Ok(found
        .into_iter()
        .filter_map(|(path, lines)| {
            let text = hash_lines(&of.text(&path)?);
            Some((path, FileCoverage { lines, text }))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn show(lines: &Lines) -> Vec<String> {
        lines
            .iter()
            .map(|(l, c)| format!("{}:{}{}", l + 1, c.hits, if c.partial { "~" } else { "" }))
            .collect()
    }

    #[test]
    fn lcov_lines_and_branches() {
        let text = "TN:\nSF:src/cart.js\nFNDA:3,sum\nDA:2,3\nDA:8,1\nDA:9,0\nBRDA:8,0,0,0\nBRDA:8,0,1,1\nend_of_record\nSF:/abs/x.rs\nDA:1,2\nDA:1,1\n";
        let f = parse(Format::Lcov, "", text, &Place::local(Path::new("/p")), "");
        assert_eq!(
            show(&f[Path::new("/p/src/cart.js")]),
            ["2:3", "8:1~", "9:0"]
        );
        assert_eq!(show(&f[Path::new("/abs/x.rs")]), ["1:3"]);
    }

    #[test]
    fn go_cover_profiles() {
        let text = "mode: set\nexample.com/m/a/a.go:4.2,5.1 1 1\nexample.com/m/a/a.go:8.2,8.12 1 0\nexample.com/m/a/a.go:8.12,10.3 1 1\nexample.com/m/a/a.go:4.2,5.1 1 0\n";
        let f = parse(
            Format::GoProfile,
            "",
            text,
            &Place::local(Path::new("/p")),
            "example.com/m",
        );
        assert_eq!(
            show(&f[Path::new("/p/a/a.go")]),
            ["4:1", "8:1~", "9:1", "10:1"]
        );
    }

    #[test]
    fn coverage_py_json() {
        let text = r#"{"files": {"shop.py": {"executed_lines": [1, 2], "missing_lines": [3], "missing_branches": [[2, 3]]}}}"#;
        let f = parse(
            Format::CoveragePy,
            "",
            text,
            &Place::local(Path::new("/p")),
            "",
        );
        assert_eq!(show(&f[Path::new("/p/shop.py")]), ["1:1", "2:1~", "3:0"]);
    }

    #[test]
    fn marks_follow_edits() {
        let mut f = FileCoverage {
            text: hash_lines("a\nb\nc\nd"),
            ..Default::default()
        };
        for l in 0..4 {
            f.lines.insert(l, LineCoverage::default());
        }
        let now = |t: &str| -> Vec<usize> { on_lines(&f, &hash_lines(t)).into_keys().collect() };
        assert_eq!(now("a\r\nb\r\nc\r\nd"), [0, 1, 2, 3]);
        assert_eq!(now("a\nnew\nb\nc\nd"), [0, 2, 3, 4]);
        assert_eq!(now("a\nB\nc\nd"), [0, 2, 3]);
        assert_eq!(now("a\nd"), [0, 1]);
        assert_eq!(now("a\nb\nc\nd\nd"), [0, 1, 2, 3]);
    }
}
