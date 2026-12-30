//! The tests a source file declares, for the Test Explorer: Rust's
//! `#[test]` functions in their modules, pytest's `test_*` functions and
//! `Test*` classes, the `describe`/`it`/`test` calls of Jest and Vitest,
//! Go's `Test*` functions with the subtests named by a literal, and those
//! of JUnit, TestNG, xUnit, NUnit, MSTest, GoogleTest, Catch2, doctest,
//! PHPUnit, Pest, RSpec and Minitest (`languages.rs`).
//!
//! [`crate::runnables`] finds what has a ▶ in the margin; this also knows
//! what each test is inside of, which is what the tools name tests by.

use crate::Parser;
use tree_sitter::Node;

mod languages;

/// A test, or a group that holds tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    /// The modules, classes or `describe` blocks it is in, then its name.
    pub path: Vec<String>,
    /// A module, class or `describe` block.
    pub group: bool,
    /// The line its name is on, and the last line of its body (0-based).
    pub line: usize,
    pub end: usize,
    /// Marked in the source as not to run (`#[ignore]`, `it.skip`).
    pub ignored: bool,
    /// One declaration that makes several tests (`it.each`, `rstest`), or
    /// a name only known when it runs (a template string).
    pub many: bool,
    /// The package or namespace its outermost class is in, as the language
    /// writes it.
    pub scope: String,
}

/// Deeper trees than this are generated code, not tests.
const MAX_DEPTH: usize = 150;

/// The tests of `text`, in the grammar called `grammar` (`rust`,
/// `python`, `go`, `javascript`, `typescript`, `tsx`, `java`, `csharp`,
/// `cpp`, `php`, `ruby`), in source order, each group before what it
/// holds. Groups without tests are left out.
pub fn find(grammar: &str, text: &str) -> Vec<TestCase> {
    if grammar == "cpp" {
        // macros: a syntax tree makes nothing of them
        return languages::cpp(text);
    }
    let Some(g) = crate::grammars::by_name(grammar) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&(g.language)()).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };
    let mut f = Finder {
        text,
        out: Vec::new(),
        path: Vec::new(),
        scope: String::new(),
    };
    let root = tree.root_node();
    match g.name {
        "rust" => f.rust(root),
        "python" => f.python(root),
        "go" => f.go(root),
        "javascript" | "typescript" | "tsx" => f.javascript(root, 0),
        "java" => f.java(root),
        "csharp" => f.csharp(root),
        "php" => f.php(root, 0),
        "ruby" => f.ruby(root, 0),
        _ => {}
    }
    f.out
}

struct Finder<'a> {
    text: &'a str,
    out: Vec<TestCase>,
    path: Vec<String>,
    scope: String,
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

impl<'a> Finder<'a> {
    fn str(&self, node: Node) -> &'a str {
        self.text.get(node.byte_range()).unwrap_or("")
    }

    fn field(&self, node: Node, name: &str) -> &'a str {
        node.child_by_field_name(name)
            .map(|n| self.str(n))
            .unwrap_or("")
    }

    fn push(&mut self, name: String, at: Node, whole: Node, ignored: bool, many: bool) {
        let mut path = self.path.clone();
        path.push(name);
        self.out.push(TestCase {
            path,
            group: false,
            line: at.start_position().row,
            end: whole.end_position().row,
            ignored,
            many,
            scope: self.scope.clone(),
        });
    }

    /// Adds group `name` with what `inside` finds, unless that is nothing.
    fn group(
        &mut self,
        name: String,
        at: Node,
        whole: Node,
        many: bool,
        inside: impl FnOnce(&mut Self),
    ) {
        let before = self.out.len();
        self.push(name.clone(), at, whole, false, many);
        self.out[before].group = true;
        self.path.push(name);
        inside(self);
        self.path.pop();
        if self.out.len() == before + 1 {
            self.out.pop();
        }
    }

    fn rust(&mut self, node: Node) {
        let mut test = false;
        let mut many = false;
        let mut ignored = false;
        for n in children(node) {
            match n.kind() {
                "attribute_item" => {
                    let inner = self.str(n);
                    let inner = inner.trim_start_matches("#[").trim_end_matches(']').trim();
                    let name = inner.split(['(', '=', ' ', '\n']).next().unwrap_or("");
                    match name.rsplit("::").next().unwrap_or("").trim() {
                        // #[test], #[tokio::test], #[wasm_bindgen_test]...
                        "test" | "wasm_bindgen_test" | "quickcheck" | "gpui_test" => test = true,
                        "rstest" | "test_case" | "test_matrix" | "parameterized" => {
                            test = true;
                            many = true;
                        }
                        "ignore" => ignored = true,
                        _ => {}
                    }
                    continue;
                }
                "line_comment" | "block_comment" => continue,
                "function_item" if test => {
                    if let Some(name) = n.child_by_field_name("name") {
                        self.push(self.str(name).to_string(), name, n, ignored, many);
                    }
                }
                "mod_item" => {
                    if let (Some(name), Some(body)) =
                        (n.child_by_field_name("name"), n.child_by_field_name("body"))
                    {
                        let text = self.str(name).to_string();
                        self.group(text, name, n, false, |f| f.rust(body));
                    }
                }
                _ => {}
            }
            (test, many, ignored) = (false, false, false);
        }
    }

    fn python(&mut self, node: Node) {
        for n in children(node) {
            let mut item = n;
            let mut many = false;
            let mut ignored = false;
            if n.kind() == "decorated_definition" {
                for d in children(n).into_iter().filter(|d| d.kind() == "decorator") {
                    let d = self.str(d);
                    many |= d.contains("parametrize");
                    ignored |= d.contains("mark.skip(") || d.trim_end().ends_with("mark.skip");
                }
                match n.child_by_field_name("definition") {
                    Some(d) => item = d,
                    None => continue,
                }
            }
            let Some(name) = item.child_by_field_name("name") else {
                continue;
            };
            let text = self.str(name).to_string();
            match item.kind() {
                "function_definition" if text.starts_with("test") => {
                    self.push(text, name, item, ignored, many);
                }
                "class_definition"
                    if text.starts_with("Test")
                        || self.field(item, "superclasses").contains("TestCase") =>
                {
                    if let Some(body) = item.child_by_field_name("body") {
                        self.group(text, name, item, false, |f| f.python(body));
                    }
                }
                _ => {}
            }
        }
    }

    fn go(&mut self, root: Node) {
        for n in children(root) {
            if n.kind() != "function_declaration" {
                continue;
            }
            let Some(name) = n.child_by_field_name("name") else {
                continue;
            };
            let text = self.str(name);
            // as go vet has it: Test, then nothing or not a small letter
            let is = |prefix: &str| {
                text.strip_prefix(prefix)
                    .is_some_and(|r| !r.starts_with(|c: char| c.is_lowercase()))
            };
            let params = self.field(n, "parameters");
            let takes = |t: &str| params.contains(t);
            // an example without its output is compiled but not run
            let example = is("Example") && self.str(n).to_lowercase().contains("output:");
            if !(is("Test") && takes("testing.T") || is("Fuzz") && takes("testing.F") || example)
                || text == "TestMain" && takes("testing.M")
            {
                continue;
            }
            self.push(text.to_string(), name, n, false, false);
            self.path.push(text.to_string());
            if let Some(body) = n.child_by_field_name("body") {
                self.go_subtests(body, 0);
            }
            self.path.pop();
        }
    }

    /// `t.Run("name", ...)`: go names it with `_` for its spaces.
    fn go_subtests(&mut self, node: Node, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for n in children(node) {
            if n.kind() == "call_expression" {
                let function = n.child_by_field_name("function");
                let first = n
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0));
                if let (Some(f), Some(a)) = (function, first) {
                    if f.kind() == "selector_expression"
                        && self.field(f, "field") == "Run"
                        && a.kind() == "interpreted_string_literal"
                        && !self.str(a).contains('\\')
                    {
                        let name = self.str(a).trim_matches('"').replace(' ', "_");
                        self.push(name.clone(), a, n, false, false);
                        self.path.push(name);
                        self.go_subtests(n, depth + 1);
                        self.path.pop();
                        continue;
                    }
                }
            }
            self.go_subtests(n, depth + 1);
        }
    }

    fn javascript(&mut self, node: Node, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for n in children(node) {
            let call = (n.kind() == "call_expression")
                .then(|| self.js_call(n))
                .flatten();
            let Some((group, title, at, many, ignored)) = call else {
                self.javascript(n, depth + 1);
                continue;
            };
            if group {
                let arguments = n.child_by_field_name("arguments");
                self.group(title, at, n, many, |f| {
                    if let Some(a) = arguments {
                        f.javascript(a, depth + 1);
                    }
                });
            } else {
                self.push(title, at, n, ignored, many);
            }
        }
    }

    /// A call of `describe`, `it` or `test` (with `.only`, `.each(...)`
    /// and the like): whether it is a group, its title and where that is,
    /// whether it makes several tests, and whether it is skipped.
    fn js_call(&self, call: Node<'a>) -> Option<(bool, String, Node<'a>, bool, bool)> {
        let mut many = false;
        let mut ignored = false;
        let mut f = call.child_by_field_name("function")?;
        let group = loop {
            match f.kind() {
                "identifier" => match self.str(f) {
                    "describe" | "suite" | "fdescribe" | "xdescribe" => break true,
                    "it" | "test" | "fit" => break false,
                    "xit" | "xtest" => {
                        ignored = true;
                        break false;
                    }
                    _ => return None,
                },
                "member_expression" => {
                    match self.field(f, "property") {
                        "each" | "for" => many = true,
                        "skip" | "todo" => ignored = true,
                        "only" | "concurrent" | "sequential" | "failing" | "fails" | "shuffle"
                        | "runIf" | "skipIf" => {}
                        _ => return None,
                    }
                    f = f.child_by_field_name("object")?;
                }
                "call_expression" => f = f.child_by_field_name("function")?,
                _ => return None,
            }
        };
        let arguments = call.child_by_field_name("arguments")?;
        if arguments.kind() != "arguments" {
            return None; // the table of each`...`
        }
        let first = children(arguments)
            .into_iter()
            .find(|a| a.kind() != "comment")?;
        let title = match first.kind() {
            "string" => js_unescape(&self.text[first.start_byte() + 1..first.end_byte() - 1]),
            "template_string" => {
                many |= children(first)
                    .iter()
                    .any(|c| c.kind() == "template_substitution");
                js_unescape(&self.text[first.start_byte() + 1..first.end_byte() - 1])
            }
            // describe(Cart, ...) is called "Cart"
            "identifier" => self.str(first).to_string(),
            _ => return None,
        };
        Some((group, title, first, many, ignored))
    }
}

/// The text of a JavaScript string without its quotes.
fn js_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\n') | None => {}
            Some(c) => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(grammar: &str, text: &str) -> Vec<String> {
        find(grammar, text)
            .into_iter()
            .map(|c| {
                format!(
                    "{}{}{}{}:{}",
                    if c.group { "+" } else { "" },
                    if c.ignored { "-" } else { "" },
                    if c.many { "*" } else { "" },
                    c.path.join("/"),
                    c.line + 1
                )
            })
            .collect()
    }

    #[test]
    fn rust_tests_in_their_modules() {
        let text = "fn no() {}\n#[test]\nfn top() {}\n#[cfg(test)]\nmod tests {\n  #[tokio::test(flavor = \"x\")]\n  // why\n  #[ignore = \"slow\"]\n  async fn a() {}\n  fn helper() {}\n  mod empty { fn x() {} }\n  #[rstest]\n  #[case(1)]\n  fn b(#[case] n: i32) {}\n}\n";
        assert_eq!(
            names("rust", text),
            ["top:3", "+tests:5", "-tests/a:9", "*tests/b:14"]
        );
    }

    #[test]
    fn python_functions_and_classes() {
        let text = "def test_a():\n  def test_inner(): pass\n@pytest.mark.parametrize('x', [1])\ndef test_b(x): pass\nclass TestC:\n  @pytest.mark.skip\n  def test_d(self): pass\n  def helper(self): pass\nclass Old(unittest.TestCase):\n  def test_e(self): pass\nclass Plain:\n  def test_f(self): pass\n";
        assert_eq!(
            names("python", text),
            [
                "test_a:1",
                "*test_b:4",
                "+TestC:5",
                "-TestC/test_d:7",
                "+Old:9",
                "Old/test_e:10"
            ]
        );
    }

    #[test]
    fn javascript_describe_and_it() {
        let text = "describe('cart', () => {\n  it('adds \\'up\\'', () => { expect(1) })\n  for (const n of list) {\n    test(`has ${n}`, () => {})\n  }\n  it.skip(\"later\", () => {})\n})\ntest.each([[1]])('sum %i', () => {})\ntest.each`a|b`('t $a', () => {})\nre.test('x')\ndescribe('none', () => {})\n";
        let want = [
            "+cart:1",
            "cart/adds 'up':2",
            "*cart/has ${n}:4",
            "-cart/later:6",
            "*sum %i:8",
            "*t $a:9",
        ];
        assert_eq!(names("javascript", text), want);
        assert_eq!(names("typescript", text), want);
        assert_eq!(names("tsx", text), want);
    }

    #[test]
    fn go_tests_and_literal_subtests() {
        let text = "package a\nfunc TestA(t *testing.T) {\n  t.Run(\"one two\", func(t *testing.T) {})\n  t.Run(c.name, func(t *testing.T) {})\n}\nfunc Testify(t *testing.T) {}\nfunc TestMain(m *testing.M) {}\nfunc FuzzB(f *testing.F) {}\nfunc BenchmarkC(b *testing.B) {}\nfunc ExampleD() {\n  // Output: 1\n}\nfunc ExampleE() {}\n";
        assert_eq!(
            names("go", text),
            ["TestA:2", "TestA/one_two:3", "FuzzB:8", "ExampleD:10"]
        );
    }

    #[test]
    fn java_and_csharp_methods() {
        let java = "package x;\nclass A {\n  @Test void a() {}\n  @Disabled @Test void b() {}\n  @ParameterizedTest @ValueSource(ints = {1}) void c(int n) {}\n  void no() {}\n  @Nested class B {\n    @Test void d() {}\n  }\n}\n";
        assert_eq!(
            names("java", java),
            ["+A:2", "A/a:3", "-A/b:4", "*A/c:5", "+A/B:7", "A/B/d:8"]
        );
        let cs = "namespace X;\nclass A {\n  [Fact] public void a() {}\n  [Theory, InlineData(1)] public void c(int n) {}\n  void No() {}\n}\n";
        assert_eq!(names("csharp", cs), ["+A:2", "A/a:3", "*A/c:4"]);
        assert_eq!(find("csharp", cs)[1].scope, "X");
    }

    #[test]
    fn cpp_macros() {
        let text = "#include <gtest/gtest.h>\nTEST(Math, Adds) {\n}\n// TEST(Math, Not) {}\nTEST_P(P, Pos) {\n}\n";
        assert_eq!(names("cpp", text), ["Math/Adds:2", "*P/Pos:5"]);
    }

    #[test]
    fn php_and_ruby() {
        let php = "<?php\nclass ATest extends TestCase {\n  public function testA() {}\n  public function helper() {}\n}\n";
        assert_eq!(names("php", php), ["+ATest:2", "ATest/testA:3"]);
        let pest = "<?php\nit('works', function () {});\ndescribe('cart', function () {\n  test('adds', fn () => 1);\n});\n";
        assert_eq!(names("php", pest), ["it works:2", "+cart:3", "cart/adds:4"]);
        let ruby = "describe Array do\n  it 'has one' do\n  end\n  xit 'later' do\n  end\nend\n";
        assert_eq!(
            names("ruby", ruby),
            ["+Array:1", "Array/has one:2", "-Array/later:4"]
        );
    }
}
