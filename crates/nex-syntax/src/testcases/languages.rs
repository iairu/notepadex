//! The tests of Java, C#, C++, PHP and Ruby files.

use super::{children, Finder, TestCase, MAX_DEPTH};
use tree_sitter::Node;

/// The last name of `a.b.C`, `a::C` or `\a\C`, without what follows it.
fn last_name(s: &str) -> &str {
    let s = s.split(['(', '<', ' ']).next().unwrap_or("");
    s.rsplit(['.', ':', '\\']).next().unwrap_or("")
}

impl<'a> Finder<'a> {
    /// The child of `node` of a kind.
    fn child(&self, node: Node<'a>, kind: &str) -> Option<Node<'a>> {
        children(node).into_iter().find(|c| c.kind() == kind)
    }

    // ---- Java: JUnit and TestNG ----------------------------------------------

    pub(super) fn java(&mut self, node: Node<'a>) {
        for n in children(node) {
            match n.kind() {
                "package_declaration" => {
                    let name = children(n)
                        .into_iter()
                        .find(|c| matches!(c.kind(), "identifier" | "scoped_identifier"));
                    self.scope = name.map(|c| self.str(c)).unwrap_or("").to_string();
                }
                "class_declaration" | "record_declaration" => {
                    let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    else {
                        continue;
                    };
                    // JUnit 4's @RunWith(Parameterized.class)
                    let many = self
                        .child(n, "modifiers")
                        .is_some_and(|m| self.str(m).contains("Parameterized"));
                    // JUnit 3: by the names of the methods
                    let old = last_name(
                        self.field(n, "superclass")
                            .trim_start_matches("extends")
                            .trim(),
                    ) == "TestCase";
                    let before = self.out.len();
                    self.group(self.str(name).to_string(), name, n, false, |f| {
                        for m in children(body) {
                            if m.kind() == "method_declaration" {
                                f.java_method(m, old, many);
                            }
                        }
                        f.java(body);
                    });
                    self.in_order(before);
                }
                _ => {}
            }
        }
    }

    /// The cases from `from` on as they stand in the source.
    fn in_order(&mut self, from: usize) {
        if let Some(new) = self.out.get_mut(from..) {
            new.sort_by_key(|c| (c.line, c.path.len()));
        }
    }

    fn java_method(&mut self, m: Node<'a>, old: bool, mut many: bool) {
        let Some(name) = m.child_by_field_name("name") else {
            return;
        };
        let text = self.str(name);
        let mut test = old && text.starts_with("test");
        let mut ignored = false;
        let notes = self.child(m, "modifiers").map(children).unwrap_or_default();
        for a in notes {
            if !matches!(a.kind(), "annotation" | "marker_annotation") {
                continue;
            }
            match last_name(self.field(a, "name")) {
                "Test" => {
                    test = true;
                    // TestNG's
                    many |= self.field(a, "arguments").contains("dataProvider");
                    ignored |= self
                        .field(a, "arguments")
                        .replace(' ', "")
                        .contains("enabled=false");
                }
                "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate"
                | "RetryingTest" | "CartesianTest" => {
                    test = true;
                    many = true;
                }
                "Property" | "Example" => test = true,
                "Disabled" | "Ignore" => ignored = true,
                _ => {}
            }
        }
        if test {
            self.push(text.to_string(), name, m, ignored, many);
        }
    }

    // ---- C#: xUnit, NUnit and MSTest -----------------------------------------

    pub(super) fn csharp(&mut self, node: Node<'a>) {
        for n in children(node) {
            match n.kind() {
                "file_scoped_namespace_declaration" => {
                    self.scope = self.field(n, "name").to_string();
                    // older grammars put the classes in it
                    self.csharp(n);
                }
                "namespace_declaration" => {
                    let old = self.scope.clone();
                    if !self.scope.is_empty() {
                        self.scope.push('.');
                    }
                    self.scope.push_str(self.field(n, "name"));
                    if let Some(body) = n.child_by_field_name("body") {
                        self.csharp(body);
                    }
                    self.scope = old;
                }
                "class_declaration" | "record_declaration" => {
                    let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    else {
                        continue;
                    };
                    self.group(self.str(name).to_string(), name, n, false, |f| {
                        f.csharp(body)
                    });
                }
                "method_declaration" if !self.path.is_empty() => self.csharp_method(n),
                _ => {}
            }
        }
    }

    fn csharp_method(&mut self, m: Node<'a>) {
        let Some(name) = m.child_by_field_name("name") else {
            return;
        };
        let (mut test, mut many, mut ignored) = (false, false, false);
        let lists = children(m)
            .into_iter()
            .filter(|c| c.kind() == "attribute_list");
        for a in lists.flat_map(children).filter(|a| a.kind() == "attribute") {
            let kind = last_name(self.field(a, "name"));
            let kind = kind.strip_suffix("Attribute").unwrap_or(kind);
            match kind {
                "Test" | "TestMethod" => test = true,
                "TestCase" | "TestCaseSource" | "DataTestMethod" | "DataRow" | "DynamicData" => {
                    test = true;
                    many = true;
                }
                "Ignore" | "Explicit" => ignored = true,
                // xUnit's, and those made from them (SkippableFact)
                k if k.ends_with("Fact") => test = true,
                k if k.ends_with("Theory") => {
                    test = true;
                    many = true;
                }
                _ => {}
            }
            let given = self
                .child(a, "attribute_argument_list")
                .map(|l| self.str(l).replace(' ', ""))
                .unwrap_or_default();
            ignored |= given.contains("Skip=") || given.contains("Ignore=");
        }
        if test {
            self.push(self.str(name).to_string(), name, m, ignored, many);
        }
    }

    // ---- PHP: PHPUnit and Pest -----------------------------------------------

    pub(super) fn php(&mut self, node: Node<'a>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for n in children(node) {
            match n.kind() {
                "namespace_definition" => {
                    self.scope = self.field(n, "name").to_string();
                    if let Some(body) = n.child_by_field_name("body") {
                        self.php(body, depth + 1);
                    }
                }
                "class_declaration" => {
                    let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    else {
                        continue;
                    };
                    let base = self.child(n, "base_clause").map_or("", |b| self.str(b));
                    let text = self.str(name);
                    if text.ends_with("Test") || base.trim_end().ends_with("TestCase") {
                        self.group(text.to_string(), name, n, false, |f| f.php_methods(body));
                    }
                }
                "expression_statement"
                | "arguments"
                | "argument"
                | "anonymous_function"
                | "arrow_function"
                | "compound_statement"
                | "foreach_statement" => self.php(n, depth + 1),
                "function_call_expression" | "member_call_expression" => self.pest(n, depth),
                _ => {}
            }
        }
    }

    fn php_methods(&mut self, body: Node<'a>) {
        let mut comment = "";
        for m in children(body) {
            if m.kind() == "comment" {
                comment = self.str(m);
                continue;
            }
            let said = std::mem::take(&mut comment);
            if m.kind() != "method_declaration" {
                continue;
            }
            let Some(name) = m.child_by_field_name("name") else {
                continue;
            };
            let text = self.str(name);
            let marks: Vec<&str> = m
                .child_by_field_name("attributes")
                .map(children)
                .unwrap_or_default()
                .into_iter()
                .flat_map(children)
                .map(|a| last_name(self.str(a)))
                .collect();
            let tagged = |t: &str| {
                said.lines()
                    .any(|l| l.trim_start_matches(['/', '*', ' ', '\t']).starts_with(t))
            };
            if !(text.starts_with("test") || marks.contains(&"Test") || tagged("@test")) {
                continue;
            }
            let many = marks
                .iter()
                .any(|m| m.starts_with("DataProvider") || m.starts_with("TestWith"))
                || tagged("@dataProvider")
                || tagged("@testWith");
            self.push(text.to_string(), name, m, false, many);
        }
    }

    /// `it('...', fn)`, `test('...', fn)` and `describe('...', fn)`, with
    /// what is chained after them.
    fn pest(&mut self, whole: Node<'a>, depth: usize) {
        let (mut many, mut ignored) = (false, false);
        let mut call = whole;
        while call.kind() == "member_call_expression" {
            match self.field(call, "name") {
                "with" | "repeat" => many = true,
                "skip" | "todo" => ignored = true,
                _ => {}
            }
            match call.child_by_field_name("object") {
                Some(o) => call = o,
                None => return,
            }
        }
        if call.kind() != "function_call_expression" {
            return;
        }
        let Some(arguments) = call.child_by_field_name("arguments") else {
            return;
        };
        let kind = self.field(call, "function");
        if !matches!(kind, "it" | "test" | "describe" | "todo") {
            return;
        }
        let first = children(arguments)
            .into_iter()
            .find(|a| a.kind() == "argument")
            .and_then(|a| children(a).into_iter().next());
        let Some(first) = first.filter(|f| matches!(f.kind(), "string" | "encapsed_string")) else {
            return;
        };
        let title = self.quoted(first);
        if kind == "describe" {
            self.group(title, first, whole, false, |f| f.php(arguments, depth + 1));
            return;
        }
        let title = match kind {
            "it" => format!("it {title}"),
            _ => title,
        };
        let ignored = ignored || kind == "todo";
        self.push(title, first, whole, ignored, many);
    }

    /// The text in a string's quotes.
    fn quoted(&self, node: Node<'a>) -> String {
        let s = self.str(node);
        let single = s.starts_with('\'');
        let inner = s
            .get(1..s.len().saturating_sub(1))
            .unwrap_or("")
            .to_string();
        if single {
            inner.replace("\\'", "'").replace("\\\\", "\\")
        } else {
            super::js_unescape(&inner)
        }
    }

    // ---- Ruby: RSpec and Minitest --------------------------------------------

    pub(super) fn ruby(&mut self, node: Node<'a>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for n in children(node) {
            match n.kind() {
                "module" => {
                    let old = self.scope.clone();
                    if !self.scope.is_empty() {
                        self.scope.push_str("::");
                    }
                    self.scope.push_str(self.field(n, "name"));
                    if let Some(body) = n.child_by_field_name("body") {
                        self.ruby(body, depth + 1);
                    }
                    self.scope = old;
                }
                "class" => {
                    let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    else {
                        continue;
                    };
                    let base = self.field(n, "superclass");
                    let text = self.str(name);
                    let base = base.trim_start_matches('<').trim();
                    let tests = base.ends_with("Test")
                        || base.ends_with("TestCase")
                        || base.ends_with("Spec");
                    if tests {
                        self.group(text.to_string(), name, n, false, |f| {
                            f.ruby(body, depth + 1)
                        });
                    }
                }
                "method" => {
                    if let Some(name) = n.child_by_field_name("name") {
                        let text = self.str(name);
                        if text.starts_with("test_") && !self.path.is_empty() {
                            self.push(text.to_string(), name, n, false, false);
                        }
                    }
                }
                "call" => self.ruby_call(n, depth),
                _ => self.ruby(n, depth + 1),
            }
        }
    }

    fn ruby_call(&mut self, n: Node<'a>, depth: usize) {
        let method = self.field(n, "method");
        let receiver = self.field(n, "receiver");
        let block = n.child_by_field_name("block");
        let own = receiver.is_empty() || receiver == "RSpec" || receiver == "::RSpec";
        let group = matches!(
            method,
            "describe"
                | "context"
                | "feature"
                | "fdescribe"
                | "fcontext"
                | "xdescribe"
                | "xcontext"
                | "example_group"
        );
        let test = matches!(
            method,
            "it" | "specify"
                | "example"
                | "scenario"
                | "test"
                | "fit"
                | "xit"
                | "fspecify"
                | "xspecify"
                | "xexample"
                | "fexample"
                | "its"
                | "should"
        );
        if !own || !(group || test) {
            // [1, 2].each { |n| it "..." }
            self.ruby(n, depth + 1);
            return;
        }
        let arguments = n
            .child_by_field_name("arguments")
            .map(children)
            .unwrap_or_default();
        let mut title = String::new();
        let mut many = false;
        let mut at = None;
        for a in arguments {
            let part = match a.kind() {
                "string" => {
                    many |= self.child(a, "interpolation").is_some();
                    self.quoted(a)
                }
                "constant" | "scope_resolution" => self.str(a).to_string(),
                _ => continue,
            };
            at = at.or(Some(a));
            // as RSpec joins them: `Cart#add`, `Cart when full`
            if !title.is_empty() && !part.starts_with(['#', '.']) {
                title.push(' ');
            }
            title.push_str(&part);
        }
        if group {
            let Some(block) = block else {
                return;
            };
            self.group(title, n, n, many, |f| f.ruby(block, depth + 1));
            return;
        }
        // `test` with something else than a name is some other method
        if method == "test" && at.is_none() || self.path.is_empty() {
            self.ruby(n, depth + 1);
            return;
        }
        if title.is_empty() {
            // it { is_expected.to ... }
            title = self.str(n).split_whitespace().collect::<Vec<_>>().join(" ");
            if title.chars().count() > 70 {
                title = title.chars().take(70).chain(['\u{2026}']).collect();
            }
        }
        let ignored = method.starts_with('x') || block.is_none();
        self.push(title, n, n, ignored, many);
    }
}

// ---- C++: GoogleTest, Catch2 and doctest -----------------------------------------

/// A call of a macro: where it begins, its arguments and the end of the
/// block after it.
struct Macro<'a> {
    name: &'a str,
    at: usize,
    arguments: Vec<&'a str>,
    /// Behind the closing brace of its block, or of its arguments.
    end: usize,
}

/// The position after the comment, string or character that starts at
/// `i`, if one does.
fn skip(text: &str, i: usize) -> Option<usize> {
    let b = text.as_bytes();
    let rest = &b[i..];
    let find = |from: usize, what: &str| {
        text.get(from..)
            .and_then(|t| t.find(what))
            .map_or(b.len(), |p| from + p + what.len())
    };
    if rest.starts_with(b"//") {
        return Some(find(i, "\n").saturating_sub(1).max(i + 1));
    }
    if rest.starts_with(b"/*") {
        return Some(find(i + 2, "*/"));
    }
    if rest.starts_with(b"R\"") && (i == 0 || !word(b[i - 1])) {
        let open = i + 2 + rest[2..].iter().position(|c| *c == b'(')?;
        let mark = text.get(i + 2..open)?;
        return Some(find(open, &format!("){mark}\"")));
    }
    let quote = *rest.first()?;
    // the ' of 1'000
    if quote != b'"' && (quote != b'\'' || i > 0 && b[i - 1].is_ascii_hexdigit()) {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() && b[j] != quote && b[j] != b'\n' {
        j += if b[j] == b'\\' { 2 } else { 1 };
    }
    Some((j + 1).min(b.len()))
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The position after the bracket that closes the one at `open`, and the
/// commas in between that are in no other.
fn closing(text: &str, open: usize) -> (usize, Vec<usize>) {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0usize, open);
    let mut commas = Vec::new();
    while i < b.len() {
        if let Some(next) = skip(text, i) {
            i = next;
            continue;
        }
        match b[i] {
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return (i + 1, commas);
                }
            }
            b',' if depth == 1 => commas.push(i),
            _ => {}
        }
        i += 1;
    }
    (b.len(), commas)
}

fn macros<'a>(text: &'a str, names: &[&str]) -> Vec<Macro<'a>> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if let Some(next) = skip(text, i) {
            i = next;
            continue;
        }
        if !word(b[i]) {
            // a macro's own definition is no test
            if b[i] == b'#' {
                while i < b.len() && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && word(b[i]) {
            i += 1;
        }
        let name = &text[start..i];
        let mut open = i;
        while b.get(open).is_some_and(|c| c.is_ascii_whitespace()) {
            open += 1;
        }
        if !names.contains(&name) || b.get(open) != Some(&b'(') {
            continue;
        }
        let (close, commas) = closing(text, open);
        let mut arguments = Vec::new();
        let mut from = open + 1;
        for to in commas.into_iter().chain([close.saturating_sub(1)]) {
            arguments.push(text.get(from..to).unwrap_or("").trim());
            from = to + 1;
        }
        let mut body = close;
        while b.get(body).is_some_and(|c| c.is_ascii_whitespace()) {
            body += 1;
        }
        let end = match b.get(body) {
            Some(b'{') => closing(text, body).0,
            _ => close,
        };
        out.push(Macro {
            name,
            at: start,
            arguments,
            end,
        });
        // what is in a suite's braces is looked at too
        i = close;
    }
    out
}

/// The text of the string literals `s` begins with.
fn literal(s: &str) -> Option<String> {
    let mut out = None;
    let mut rest = s.trim_start();
    while rest.starts_with('"') {
        let end = skip(rest, 0)?;
        let inner = rest.get(1..end.saturating_sub(1))?;
        out.get_or_insert_with(String::new)
            .push_str(&super::js_unescape(inner));
        rest = rest.get(end..)?.trim_start();
    }
    out
}

pub(super) fn cpp(text: &str) -> Vec<TestCase> {
    const NAMES: &[&str] = &[
        "TEST",
        "TEST_F",
        "TEST_P",
        "TYPED_TEST",
        "TYPED_TEST_P",
        "GTEST_TEST",
        "TEST_CASE",
        "TEST_CASE_METHOD",
        "TEST_CASE_FIXTURE",
        "TEST_CASE_TEMPLATE",
        "TEMPLATE_TEST_CASE",
        "TEMPLATE_TEST_CASE_METHOD",
        "SCENARIO",
        "SCENARIO_METHOD",
        "TEST_SUITE",
        "TEST_SUITE_BEGIN",
        "TEST_SUITE_END",
    ];
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let line = |at: usize| starts.partition_point(|s| *s <= at).saturating_sub(1);
    let mut out: Vec<TestCase> = Vec::new();
    // the doctest suites around: their name and their end
    let mut suites: Vec<(String, usize)> = Vec::new();
    for m in macros(text, NAMES) {
        while suites.last().is_some_and(|s| s.1 <= m.at) {
            suites.pop();
        }
        let first = m.arguments.first().copied().unwrap_or("");
        let second = m.arguments.get(1).copied().unwrap_or("");
        let (path, ignored, many) = match m.name {
            "TEST_SUITE_END" => {
                suites.pop();
                continue;
            }
            "TEST_SUITE" | "TEST_SUITE_BEGIN" => {
                let Some(name) = literal(first) else {
                    continue;
                };
                let end = if m.name == "TEST_SUITE" {
                    m.end
                } else {
                    text.len()
                };
                suites.push((name.clone(), end));
                out.push(TestCase {
                    path: vec![name],
                    group: true,
                    line: line(m.at),
                    end: line(end),
                    ignored: false,
                    many: false,
                    scope: String::new(),
                });
                continue;
            }
            "TEST" | "TEST_F" | "TEST_P" | "TYPED_TEST" | "TYPED_TEST_P" | "GTEST_TEST" => {
                let named = |s: &str| !s.is_empty() && s.bytes().all(word);
                if m.arguments.len() != 2 || !named(first) || !named(second) {
                    continue;
                }
                let many = matches!(m.name, "TEST_P" | "TYPED_TEST" | "TYPED_TEST_P");
                let off = first.starts_with("DISABLED_") || second.starts_with("DISABLED_");
                (vec![first.to_string(), second.to_string()], off, many)
            }
            _ => {
                let fixture = matches!(
                    m.name,
                    "TEST_CASE_METHOD"
                        | "TEST_CASE_FIXTURE"
                        | "TEMPLATE_TEST_CASE_METHOD"
                        | "SCENARIO_METHOD"
                );
                let title = if fixture { second } else { first };
                let Some(mut name) = literal(title) else {
                    continue;
                };
                if m.name.starts_with("SCENARIO") {
                    name = format!("Scenario: {name}");
                }
                // Catch2's [.] and doctest's * skip()
                let given = m.arguments.join(",");
                let off = given.contains("[.") || given.contains("skip()");
                (vec![name], off, m.name.contains("TEMPLATE"))
            }
        };
        let within = suites
            .last()
            .filter(|_| path.len() == 1)
            .map(|s| s.0.clone());
        out.push(TestCase {
            path: within.into_iter().chain(path).collect(),
            group: false,
            line: line(m.at),
            end: line(m.end.saturating_sub(1)),
            ignored,
            many,
            scope: String::new(),
        });
    }
    // suites without tests
    let filled: Vec<String> = out
        .iter()
        .filter(|c| !c.group && c.path.len() == 2)
        .map(|c| c.path[0].clone())
        .collect();
    out.retain(|c| !c.group || filled.contains(&c.path[0]));
    out
}
