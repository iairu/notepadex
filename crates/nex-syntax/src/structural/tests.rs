use super::*;
use crate::Registry;

fn parser(grammar: &str) -> tree_sitter::Parser {
    Registry::new().parser_of(grammar).expect("a grammar").1
}

fn try_find(grammar: &str, pattern: &str, text: &str) -> Result<Vec<String>, String> {
    let mut p = parser(grammar);
    let pattern = Pattern::compile(&mut p, grammar, pattern)?;
    let found = pattern.find(&mut p, text);
    assert_eq!(found.given_up, 0);
    assert!(found.matches.is_empty() || pattern.may_match(text));
    Ok(found
        .matches
        .iter()
        .map(|m| text[m.range.clone()].to_string())
        .collect())
}

fn find(grammar: &str, pattern: &str, text: &str) -> Vec<String> {
    try_find(grammar, pattern, text).unwrap_or_else(|e| panic!("{grammar}: {pattern}: {e}"))
}

fn replace(grammar: &str, pattern: &str, with: &str, text: &str) -> String {
    let mut p = parser(grammar);
    let pattern = Pattern::compile(&mut p, grammar, pattern).unwrap();
    let template = Template::new(with, &pattern).unwrap();
    let found = pattern.find(&mut p, text);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    for e in edits(text, &found.matches, &template, eol).iter().rev() {
        out.replace_range(e.range.clone(), &e.text);
    }
    out
}

#[test]
fn metavariables_are_capitals() {
    let v = |a, n: &str| Piece::Var(a, n.into());
    let t = |s: &str| Piece::Text(s.into());
    assert_eq!(
        pieces("f($A, $$$REST)$$OP$_"),
        [
            t("f("),
            v(Arity::One, "A"),
            t(", "),
            v(Arity::Many, "REST"),
            t(")"),
            v(Arity::Any, "OP"),
            v(Arity::One, "_"),
        ]
    );
    // PHP and shell variables, prices, an escaped one
    assert_eq!(
        pieces(r"$foo $Foo $1 $$ \$HOME"),
        [t("$foo $Foo $1 $$ $HOME")]
    );
    assert_eq!(pieces("$$$"), [v(Arity::Many, "")]);
}

#[test]
fn white_space_comments_and_strings() {
    let text = "foo(a,b);\nfoo( a, // one\n  b );\n\"foo(a, b)\"; // foo(a, b)\nfoo(a, c);\nfoo(a, b, c);\n";
    assert_eq!(
        find("javascript", "foo(a, b)", text),
        ["foo(a,b)", "foo( a, // one\n  b )"]
    );
    // a string is compared as it is
    assert_eq!(
        find("javascript", "f(' ')", "f(' '); f('  '); f('')"),
        ["f(' ')"]
    );
    assert_eq!(
        find("c", "f(\"a b\")", "void g(){f(\"a b\");f(\"a  b\");}"),
        ["f(\"a b\")"]
    );
}

#[test]
fn the_same_metavariable_is_the_same_code() {
    let text = "a.b == a . b; a.b == a.c; x == x;";
    assert_eq!(
        find("javascript", "$A == $A", text),
        ["a.b == a . b", "x == x"]
    );
    assert_eq!(find("javascript", "$_ == $_", text).len(), 3);
    assert!(try_find("javascript", "f($A, $$$A)", "").is_err());
}

#[test]
fn any_number_of_nodes() {
    let text = "f(); f(1); f(1, 2); f(1, 2, 3); g(1)";
    assert_eq!(find("javascript", "f($$$)", text).len(), 4);
    assert_eq!(find("javascript", "f($$$ARGS)", text).len(), 4);
    assert_eq!(find("javascript", "f($A)", text), ["f(1)"]);
    assert_eq!(find("javascript", "f($A, $$$REST)", text).len(), 3);
    assert_eq!(find("javascript", "f($$$A, $LAST)", text).len(), 3);
    assert_eq!(
        find("javascript", "f($$$, 2, $$$)", text),
        ["f(1, 2)", "f(1, 2, 3)"]
    );
}

#[test]
fn operators() {
    let text = "a + b; a == b; a && b; a = b;";
    assert_eq!(find("javascript", "$A + $B", text), ["a + b"]);
    assert_eq!(find("javascript", "a $$OP b", text).len(), 4);
    assert_eq!(
        find(
            "python",
            "$A $$OP $B",
            "x = a < b\ny = a + b\nz = a and b\n"
        )
        .len(),
        6
    );
}

#[test]
fn incomplete_patterns_are_refused() {
    for p in ["", "  ", "foo(", "$A", "$$$A", "if ($A"] {
        assert!(try_find("javascript", p, "foo(a)").is_err(), "{p}");
    }
}

#[test]
fn every_language_has_calls_blocks_and_parts() {
    let cases: &[(&str, &str, &str, &[&str])] = &[
        (
            "rust",
            "$X.unwrap()",
            "fn f() { a.b().unwrap(); c.unwrap_or(1); }",
            &["a.b().unwrap()"],
        ),
        (
            "rust",
            "Vec<$T>",
            "fn f(a: Vec<u8>) -> Vec<Vec<i32>> {}",
            &["Vec<u8>", "Vec<Vec<i32>>", "Vec<i32>"],
        ),
        (
            "rust",
            "println!($$$A)",
            "fn f() { println!(\"{}\", 1); print!(); }",
            &["println!(\"{}\", 1)"],
        ),
        (
            "rust",
            "Some($X) => $E",
            "fn f() { match a { Some(b) => b, None => 1 } }",
            &["Some(b) => b"],
        ),
        (
            "rust",
            "struct $N { $$$F }",
            "struct A { x: u8, y: u8 }\nstruct B;",
            &["struct A { x: u8, y: u8 }"],
        ),
        (
            "rust",
            "fn $F($$$P) -> $R { $$$B }",
            "fn a(x: u8) -> u8 { x }\nfn b() {}",
            &["fn a(x: u8) -> u8 { x }"],
        ),
        (
            "rust",
            "if let Some($X) = $E { $$$ }",
            "fn f() { if let Some(a) = b { c(); d } }",
            &["if let Some(a) = b { c(); d }"],
        ),
        (
            "c",
            "free($P)",
            "int main() { free(a); free(b->c); }",
            &["free(a)", "free(b->c)"],
        ),
        ("c", "free($P);", "int main() { free(a); }", &["free(a);"]),
        (
            "c",
            "if ($C) { $$$B }",
            "void f() { if (a) { b(); c(); } }",
            &["if (a) { b(); c(); }"],
        ),
        (
            "cpp",
            "std::vector<$T> $V;",
            "void f() { std::vector<int> v; }",
            &["std::vector<int> v;"],
        ),
        (
            "java",
            "System.out.println($X)",
            "class A { void f() { System.out.println(1); } }",
            &["System.out.println(1)"],
        ),
        (
            "java",
            "public $T $F($$$P) { $$$B }",
            "class A { public int f(int a, int b) { return a; } }",
            &["public int f(int a, int b) { return a; }"],
        ),
        (
            "csharp",
            "Console.WriteLine($X);",
            "class A { void F() { Console.WriteLine(1); } }",
            &["Console.WriteLine(1);"],
        ),
        (
            "go",
            "if err != nil { $$$B }",
            "package p\nfunc f() {\n\tif err != nil {\n\t\treturn err\n\t}\n}\n",
            &["if err != nil {\n\t\treturn err\n\t}"],
        ),
        (
            "go",
            "fmt.Println($$$A)",
            "package p\nfunc f() { fmt.Println(1, 2) }",
            &["fmt.Println(1, 2)"],
        ),
        (
            "python",
            "print($$$A)",
            "def f():\n    print(1, x)\n",
            &["print(1, x)"],
        ),
        (
            "python",
            "if $C:\n    $B",
            "if a:\n    b()\nif c:\n    d()\n    e()\n",
            &["if a:\n    b()"],
        ),
        (
            "python",
            "def $F($$$P): $$$B",
            "def f(a, b=1):\n    x = 1\n    return x\n",
            &["def f(a, b=1):\n    x = 1\n    return x"],
        ),
        (
            "javascript",
            "{ a: $X }",
            "f({ a: 1 }); f({ a: 1, b: 2 })",
            &["{ a: 1 }"],
        ),
        (
            "javascript",
            "if ($C) $B",
            "if (a) b(); if (a) { b() } else c()",
            &["if (a) b();"],
        ),
        (
            "javascript",
            "function $F($$$P) { $$$B }",
            "async function f(a, b = 1) { g(); return 1 }",
            &["async function f(a, b = 1) { g(); return 1 }"],
        ),
        (
            "tsx",
            "<$T $$$P>$$$C</$T>",
            "x = <a href=\"b\" c>d<b/></a>",
            &["<a href=\"b\" c>d<b/></a>"],
        ),
        (
            "typescript",
            "$X as any",
            "let a = b as any; let c = d as string",
            &["b as any"],
        ),
        (
            "php",
            "mysql_query($$$A)",
            "<?php mysql_query($a, $b); foo($a);",
            &["mysql_query($a, $b)"],
        ),
        ("ruby", "puts $X", "puts 1\nputs 1, 2\n", &["puts 1"]),
        (
            "css",
            "color: $C;",
            "a { color: red; background: blue }",
            &["color: red;"],
        ),
        (
            "json",
            "\"a\": $V",
            "{\"a\": 1, \"b\": {\"a\": [1, 2]}}",
            &["\"a\": 1", "\"a\": [1, 2]"],
        ),
        (
            "json",
            "{$$$, \"b\": $V, $$$}",
            "[{\"a\": 1, \"b\": 2}, {\"b\": 3}, {\"c\": 1}]",
            &["{\"a\": 1, \"b\": 2}", "{\"b\": 3}"],
        ),
        ("bash", "echo $X", "echo hi\necho a b\n", &["echo hi"]),
        (
            "lua",
            "print($$$A)",
            "print(1, 2)\nfoo()\n",
            &["print(1, 2)"],
        ),
        ("swift", "print($X)", "func f() { print(a) }", &["print(a)"]),
        (
            "scala",
            "println($X)",
            "object A { def f = println(1) }",
            &["println(1)"],
        ),
        (
            "dart",
            "print($X);",
            "void main() { print(1); }",
            &["print(1);"],
        ),
        ("zig", "foo($X)", "fn f() void { foo(1); }", &["foo(1)"]),
        (
            "yaml",
            "image: $X",
            "a:\n  image: b\n  c: d\n",
            &["image: b"],
        ),
        (
            "toml",
            "version = $X",
            "version = \"1\"\nname = \"a\"\n",
            &["version = \"1\""],
        ),
        ("html", "<b>$$$X</b>", "<p><b>hi</b></p>", &["<b>hi</b>"]),
    ];
    let mut wrong = Vec::new();
    for (g, p, text, want) in cases {
        let got = try_find(g, p, text);
        if got.as_deref().ok() != Some(&want.iter().map(|s| s.to_string()).collect::<Vec<_>>()) {
            wrong.push(format!("{g}: {p}\n  got  {got:?}\n  want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn siblings_in_a_row() {
    let text = "function f() { lock(a); work(); unlock(a); lock(b); unlock(c) }";
    assert_eq!(
        find("javascript", "lock($A); $$$ unlock($A);", text),
        ["lock(a); work(); unlock(a);"]
    );
    assert_eq!(
        find(
            "python",
            "a = $X\nb = $X",
            "def f():\n    a = 1\n    b = 1\n    c = 2\n"
        ),
        ["a = 1\n    b = 1"]
    );
}

#[test]
fn replaces() {
    assert_eq!(
        replace(
            "javascript",
            "assertEqual($A, $B)",
            "expect($A).toBe($B)",
            "assertEqual(f(1, 2), x);"
        ),
        "expect(f(1, 2)).toBe(x);"
    );
    // matches inside a match
    assert_eq!(
        replace(
            "rust",
            "old($X)",
            "new($X, 0)",
            "fn f() { old(old(1) + old(2)); }"
        ),
        "fn f() { new(new(1, 0) + new(2, 0), 0); }"
    );
    // nothing for $$$: no comma is left behind
    let text = "f(a); f(a, b, c); f(a, b,);";
    assert_eq!(
        replace("javascript", "f($A, $$$R)", "g($A, $$$R)", text),
        "g(a); g(a, b, c); g(a, b);"
    );
    assert_eq!(
        replace("javascript", "f($A, $$$R)", "g($$$R, $A)", text),
        "g(a); g(b, c, a); g(b, a);"
    );
}

#[test]
fn replacing_with_nothing_takes_the_line() {
    let text = "a();\n  console.log(1);\nb(); console.log(2); c();\n";
    assert_eq!(
        replace("javascript", "console.log($$$);", "", text),
        "a();\nb();  c();\n"
    );
}

#[test]
fn replacements_are_indented_as_their_place() {
    let text = "def f():\n    if a:\n        x()\n        y()\n";
    assert_eq!(
        replace("python", "if a:\n    $$$B", "$$$B", text),
        "def f():\n    x()\n    y()\n"
    );
    assert_eq!(
        replace(
            "python",
            "if a:\n    $$$B",
            "with b:\n    if a:\n        $$$B",
            text
        ),
        "def f():\n    with b:\n        if a:\n            x()\n            y()\n"
    );
    // the lines of a string stay as they are
    let text = "def f():\n    if a:\n        x('''\n        z\n''')\n        y()\n";
    assert_eq!(
        replace("python", "if a:\n    $$$B", "$$$B", text),
        "def f():\n    x('''\n        z\n''')\n    y()\n"
    );
}

#[test]
fn line_ends_are_kept() {
    assert_eq!(
        replace(
            "javascript",
            "f($A);",
            "a();\nb($A);",
            "{\r\n  f(1);\r\n}\r\n"
        ),
        "{\r\n  a();\r\n  b(1);\r\n}\r\n"
    );
}

#[test]
fn a_replacement_knows_its_metavariables() {
    let mut p = parser("javascript");
    let pattern = Pattern::compile(&mut p, "javascript", "f($A, $$$B, $_C, 'x$D', '$E')").unwrap();
    // what is all of a string can be one, but not a part of it
    let names: Vec<&str> = pattern.vars().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["A", "B", "E"]);
    assert!(Template::new("g($A, $B)", &pattern).is_ok());
    assert_eq!(
        Template::new("g($X)", &pattern).unwrap_err(),
        "$X is not in the pattern"
    );
    assert!(Template::new(r"g(\$X)", &pattern).is_ok());
}
