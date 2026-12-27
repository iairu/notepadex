use super::*;

fn spans_text<'a>(reg: &Registry, text: &'a str, spans: &[Span]) -> Vec<(&'a str, String)> {
    spans
        .iter()
        .map(|s| (&text[s.start..s.end], reg.key(s.key).unwrap().1.to_string()))
        .collect()
}

#[test]
fn every_builtin_query_compiles() {
    let mut reg = Registry::new();
    for g in grammars::all() {
        reg.builtin(g.name);
    }
    for g in grammars::all() {
        assert!(
            reg.builtin(g.name).is_some(),
            "{}: {:#?}",
            g.name,
            reg.errors
        );
    }
    // the queries of zedex fit the grammars exactly
    let zed = [
        "bash",
        "c",
        "cpp",
        "css",
        "diff",
        "go",
        "html",
        "javascript",
        "jsdoc",
        "json",
        "jsonc",
        "markdown",
        "markdown-inline",
        "python",
        "regex",
        "rust",
        "tsx",
        "typescript",
        "yaml",
    ];
    for e in &reg.errors {
        assert!(!zed.iter().any(|z| e.starts_with(&format!("{z} "))), "{e}");
    }
    eprintln!("{:#?}", reg.errors);
}

#[test]
fn highlights_rust() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "fn main() {\n    let s = \"hi\"; // note\n}\n";
    doc.set_text(text.to_string());
    let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
    let got = spans_text(&reg, text, &spans);
    assert!(got.contains(&("fn", "keyword".into())), "{got:?}");
    assert!(got.contains(&("\"hi\"", "string".into())), "{got:?}");
    assert!(
        got.iter()
            .any(|(t, c)| *t == "// note" && c.starts_with("comment")),
        "{got:?}"
    );
    // spans are in order and do not overlap
    for w in spans.windows(2) {
        assert!(w[0].end <= w[1].start);
    }
}

#[test]
fn keeps_up_with_edits() {
    let mut reg = Registry::new();
    let config = reg.builtin("c").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    doc.set_text("int x = 1;\n".into());
    doc.set_text("int x = 1;\n/* hi */ int y;\n".into());
    doc.set_text("int x = 1;\n/* hé */ int y;\n".into());
    let text = doc.text().to_string();
    let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
    let got = spans_text(&reg, &text, &spans);
    assert!(got.contains(&("/* hé */", "comment".into())), "{got:?}");
    assert!(!doc.tree().unwrap().root_node().has_error());
}

#[test]
fn highlights_only_what_is_asked() {
    let mut reg = Registry::new();
    let config = reg.builtin("python").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "def f():\n    return 'x'\n";
    doc.set_text(text.into());
    let start = text.find("return").unwrap();
    let spans = doc.highlights(&mut reg, start..text.len(), &|_| true);
    assert!(spans.iter().all(|s| s.start >= start));
    assert!(!spans.is_empty());
}

#[test]
fn unstyled_captures_let_the_outer_one_show() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "fn f() { g(1) }";
    doc.set_text(text.into());
    let reg2 = &reg as *const Registry;
    // only "function" captures are styled
    let keep = |k: u32| unsafe { &*reg2 }.key(k).unwrap().1.starts_with("function");
    let spans = doc.highlights(&mut reg, 0..text.len(), &keep);
    let got: Vec<&str> = spans.iter().map(|s| &text[s.start..s.end]).collect();
    assert_eq!(got, vec!["f", "g"]);
}

#[test]
fn injects_languages() {
    let mut reg = Registry::new();
    let config = reg.builtin("html").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "<p>x</p><script>let a = 1;</script>";
    doc.set_text(text.into());
    let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
    let got = spans_text(&reg, text, &spans);
    assert!(
        got.iter()
            .any(|(t, c)| *t == "let" && c.starts_with("keyword")),
        "{got:?}"
    );

    let config = reg.builtin("markdown").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "# Title\n\nSome *em* text\n\n- [ ] a\n- [x] b\n\n```rust\nfn x() {}\n```\n";
    doc.set_text(text.into());
    let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
    let got = spans_text(&reg, text, &spans);
    assert!(
        got.iter()
            .any(|(t, c)| *t == "fn" && c.starts_with("keyword")),
        "{got:?}"
    );
    assert!(got.iter().any(|(_, c)| c.starts_with("title")), "{got:?}");
    for want in [
        ("[ ]", "constant.task.markup"),
        ("[x]", "string.task.markup"),
    ] {
        assert!(got.iter().any(|(t, c)| (*t, &**c) == want), "{got:?}");
    }
}

#[test]
fn picks_grammars_like_notepad_plus_plus() {
    use nex_core::lang;
    use std::path::Path;
    let g = |p: &str| {
        grammars::for_npp_language(
            lang::detect(Path::new(p)),
            Path::new(p).file_name().and_then(|f| f.to_str()),
        )
        .map(|g| g.name)
    };
    assert_eq!(g("a.rs"), Some("rust"));
    assert_eq!(g("a.h"), Some("cpp"));
    assert_eq!(g("App.tsx"), Some("tsx"));
    assert_eq!(g("a.ts"), Some("typescript"));
    assert_eq!(g("README.md"), Some("markdown"));
    assert_eq!(g("notes.txt"), None);
    assert_eq!(g("Makefile"), Some("make"));
    assert_eq!(g("x.cs"), Some("csharp"));
    // every grammar's Notepad++ language exists in the Style Configurator
    let sheet = StyleSheet::default_theme();
    for gr in grammars::all() {
        assert!(
            sheet.has_lexer(gr.lexer) || gr.lexer == "markdown",
            "{}",
            gr.lexer
        );
    }
}

#[test]
fn diff_finds_the_edit() {
    let e = syntax::diff("abc\ndef", "abc\nXdef");
    assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (4, 4, 5));
    assert_eq!((e.start_position.row, e.start_position.column), (1, 0));
    let e = syntax::diff("aaa", "aa");
    assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (2, 3, 2));
    let e = syntax::diff("é", "è");
    assert_eq!((e.start_byte, e.old_end_byte, e.new_end_byte), (0, 2, 2));
}

#[test]
fn leaves_out_patterns_for_other_grammar_versions() {
    let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    let src = "(identifier) @variable\n; note (\n(no_such_node) @x\n[\"fn\" \"nope_kw\"] @keyword\n(string_literal) @string\n";
    let (q, dropped) = registry::lenient_query(&lang, src).unwrap();
    assert_eq!(dropped.len(), 2, "{dropped:?}");
    assert_eq!(q.pattern_count(), 2);
}

#[test]
fn grammars_compile_in_the_background() {
    use crate::Loading;
    let mut registry = Registry::new();
    let (send, woken) = std::sync::mpsc::channel();
    let send = std::sync::Mutex::new(send);
    registry.set_wake(move || {
        let _ = send.lock().unwrap().send(());
    });
    assert!(matches!(registry.builtin_nowait("rust"), Loading::Pending));
    woken
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("woken when ready");
    match registry.builtin_nowait("rust") {
        Loading::Ready(Some(config)) => assert_eq!(config.name, "rust"),
        _ => panic!("rust is ready"),
    }
    // one that is still compiling is waited for
    assert!(matches!(registry.builtin_nowait("cpp"), Loading::Pending));
    assert!(registry.builtin("cpp").is_some());
    assert!(matches!(
        registry.builtin_nowait("cpp"),
        Loading::Ready(Some(_))
    ));
    assert!(matches!(
        registry.builtin_nowait("no such grammar"),
        Loading::Ready(None)
    ));
}

/// `wasm/build-grammars.mjs` builds, for the web app, the grammars that it
/// fetches when a document needs one: those that only the desktop build
/// links in.
#[test]
fn web_grammar_modules_match_the_full_grammars() {
    let script = include_str!("../wasm/build-grammars.mjs");
    let list = script
        .split("export const GRAMMARS = [")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("the GRAMMARS list of build-grammars.mjs");
    let names: Vec<&str> = list
        .lines()
        .filter_map(|l| l.trim().strip_prefix("[\""))
        .filter_map(|l| l.split('"').next())
        .collect();
    assert_eq!(names, grammars::FULL_NAMES);
}

/// Documents typed in, long enough to be parsed in the background, have
/// the tree in the end that parsing them from scratch makes.
#[test]
fn a_long_document_ends_up_with_its_own_tree() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    let item = "fn item(a: &str) -> u32 { let s = \"é\"; g(a, s) }\n";
    let mut text = item.repeat(4_000);
    doc.set_text(text.clone());
    let middle = item.len() * 2_000;
    // leaves a string open, then a comment, and closes them again
    let mut at = middle;
    let mut waited = false;
    for typed in ["\"", "x", "\"", ";", "/", "*", "é", "*", "/", "\n"] {
        let mut new = text.clone();
        new.insert_str(at, typed);
        let edit = crate::syntax::diff(&text, &new);
        let inserted = &new[edit.start_byte..edit.new_end_byte];
        assert!(doc.edit(&edit, inserted));
        assert_eq!(doc.text(), new);
        waited |= doc.pending();
        // drawn meanwhile, from the tree there is
        let shown = at - 200..at + 200;
        let spans = doc.highlights(&mut reg, shown.clone(), &|_| true);
        assert!(spans.iter().all(|s| shown.contains(&s.start)));
        (at, text) = (at + typed.len(), new);
    }
    assert!(waited, "no edit was parsed in the background");
    doc.finish();
    let mut fresh = DocSyntax::new(&mut reg, config);
    fresh.set_text(text.clone());
    let all = |d: &mut DocSyntax, reg: &mut Registry| d.highlights(reg, 0..text.len(), &|_| true);
    assert_eq!(all(&mut doc, &mut reg), all(&mut fresh, &mut reg));
    assert!(!doc.tree().unwrap().root_node().has_error());
}

/// A long text is parsed in the background the first time too, and can be
/// typed in meanwhile.
#[test]
fn a_long_document_begins_in_the_background() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    let item = "fn item(a: &str) -> u32 { let s = \"é\"; g(a, s) }\n";
    let text = item.repeat(crate::LONG / item.len() + 1);
    doc.begin(text.clone());
    assert!(doc.beginning());
    let new = format!("struct A;\n{text}");
    let edit = crate::syntax::diff(&text, &new);
    assert!(doc.edit(&edit, &new[edit.start_byte..edit.new_end_byte]));
    assert_eq!(doc.text(), new);
    doc.finish();
    assert!(!doc.beginning());
    let mut fresh = DocSyntax::new(&mut reg, config);
    fresh.set_text(new.clone());
    let all = |d: &mut DocSyntax, reg: &mut Registry| d.highlights(reg, 0..new.len(), &|_| true);
    assert_eq!(all(&mut doc, &mut reg), all(&mut fresh, &mut reg));
}

/// A part of a long text is short, and typing in it waits for no parse.
#[test]
fn edits_of_a_part_are_parsed_in_the_background() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    doc.edits_behind();
    let text = "fn item(a: &str) -> u32 { g(a) }\n";
    doc.set_text(text.to_string());
    assert!(!doc.pending());
    let new = text.replace("item", "entry");
    let edit = crate::syntax::diff(text, &new);
    assert!(doc.edit(&edit, &new[edit.start_byte..edit.new_end_byte]));
    assert!(doc.pending());
    doc.finish();
    let mut fresh = DocSyntax::new(&mut reg, config);
    fresh.set_text(new.clone());
    let all = |d: &mut DocSyntax, reg: &mut Registry| d.highlights(reg, 0..new.len(), &|_| true);
    assert_eq!(all(&mut doc, &mut reg), all(&mut fresh, &mut reg));
}

/// After Replace All, and its undo, a long text is parsed anew in the
/// background, also when that comes while it is parsed already.
#[test]
fn an_edit_all_over_a_long_document_is_parsed_in_the_background() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    let item = "fn item(a: &str) -> u32 { let s = \"é\"; g(a, s) }\n";
    let text = item.repeat(2 * crate::syntax::WIDE / item.len() + 1);
    let replaced = text.replace("item", "entry");
    let edit = |doc: &mut DocSyntax, new: &str| {
        let edit = crate::syntax::diff(doc.text(), new);
        assert!(doc.edit(&edit, &new[edit.start_byte..edit.new_end_byte]));
        assert!(doc.beginning());
        assert_eq!(doc.text(), new);
    };
    let is_right = |doc: &mut DocSyntax, reg: &mut Registry| {
        doc.finish();
        let mut fresh = DocSyntax::new(reg, config.clone());
        fresh.set_text(doc.text().to_string());
        let all = 0..doc.text().len();
        let spans = doc.highlights(reg, all.clone(), &|_| true);
        assert!(spans == fresh.highlights(reg, all, &|_| true));
    };
    doc.set_text(text.clone());
    edit(&mut doc, &replaced);
    is_right(&mut doc, &mut reg);
    edit(&mut doc, &text);
    edit(&mut doc, &replaced);
    let typed = format!("struct A;\n{replaced}");
    let one = crate::syntax::diff(&replaced, &typed);
    assert!(doc.edit(&one, &typed[one.start_byte..one.new_end_byte]));
    is_right(&mut doc, &mut reg);
    // a text whose changes are not known
    doc.begin(typed.replace("struct A", "struct B"));
    assert!(doc.pending() && !doc.beginning());
    is_right(&mut doc, &mut reg);
    doc.begin(text);
    assert!(doc.beginning());
    is_right(&mut doc, &mut reg);
}

/// Edits all over a long text, made at once, leave what is between them
/// parsed, also when they come while it is parsed already.
#[test]
fn many_edits_go_on_from_the_tree() {
    type Edits = Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>;
    // puts `new` in place of every `nth` `old`
    let replace = |text: &str, old: &str, new: &str, nth: usize| -> (String, Edits) {
        let (mut out, mut edits, mut last) = (String::new(), Vec::new(), 0);
        for (at, _) in text.match_indices(old).step_by(nth) {
            out.push_str(&text[last..at]);
            edits.push((at..at + old.len(), out.len()..out.len() + new.len()));
            out.push_str(new);
            last = at + old.len();
        }
        out.push_str(&text[last..]);
        (out, edits)
    };
    let mut reg = Registry::new();
    let items = [
        (
            "rust",
            "fn item(a: &str) -> u32 {\n    let s = \"é\"; g(a, s)\n}\n",
        ),
        (
            "html",
            "<p class=\"item\">é</p>\n<script>\nlet s = g(\"item\");\n</script>\n",
        ),
    ];
    for (name, item) in items {
        let config = reg.builtin(name).unwrap();
        // few are made at once, and many in the background
        for count in [40, 3_000] {
            let text = item.repeat(count.max(2 * crate::LONG / item.len()));
            let mut doc = DocSyntax::new(&mut reg, config.clone());
            doc.set_text(text.clone());
            doc.highlights(&mut reg, 0..2_000, &|_| true);
            let nth = text.matches("item").count() / count;
            let steps = [
                ("item", "a_longer_one", nth, false),
                ("é", "", 2 * nth, false),
                (" s ", " s\n\n ", nth, true),
                ("g(", "h(", 3 * nth, true),
            ];
            for (old, new, nth, wait) in steps {
                let (text, edits) = replace(doc.text(), old, new, nth.max(1));
                assert!(edits.len() > 5);
                assert!(doc.edit_many(&edits, text.clone()));
                assert_eq!(doc.text(), text);
                // typed on meanwhile
                let typed = format!("{text}\n");
                let one = crate::syntax::diff(&text, &typed);
                assert!(doc.edit(&one, "\n"));
                if !wait {
                    continue;
                }
                doc.finish();
                let mut fresh = DocSyntax::new(&mut reg, config.clone());
                fresh.set_text(typed.clone());
                let all = 0..typed.len();
                let spans = doc.highlights(&mut reg, all.clone(), &|_| true);
                assert!(
                    spans == fresh.highlights(&mut reg, all, &|_| true),
                    "{name}"
                );
                let nodes = |d: &DocSyntax| d.tree().unwrap().root_node().to_sexp();
                assert!(nodes(&doc) == nodes(&fresh), "{name}");
            }
            // edits that are not those of the text
            let text = doc.text().to_string();
            assert!(!doc.edit_many(&[(0..0, 0..1)], text.clone()));
            assert!(!doc.edit_many(&[(3..4, 3..4), (1..2, 1..2)], text.clone()));
            let far = text.len() + 1;
            assert!(!doc.edit_many(&[(far..far, far..far)], text.clone()));
            assert_eq!(doc.text(), text);
        }
    }
}

/// A code block that is not closed has all that is after it: drawing does
/// not wait until that is parsed.
#[test]
fn a_long_injection_is_not_waited_for() {
    let mut reg = Registry::new();
    let config = reg.builtin("markdown").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let item = "fn item(a: &str) -> u32 { g(a, 1) }\n";
    let code = item.repeat(crate::syntax::SHORT / item.len() + 1);
    doc.set_text(format!("# Title\n\n```rust\n{code}"));
    let shown = 0..200;
    let trees = doc.trees();
    let (_, whole) = doc.highlights_soon(&mut reg, shown.clone(), &|_| true);
    assert!(!whole);
    // it is still the one that is being parsed after an edit before it
    let new = doc.text().replacen("Title", "Long title", 1);
    let edit = crate::syntax::diff(doc.text(), &new);
    assert!(doc.edit(&edit, &new[edit.start_byte..edit.new_end_byte]));
    doc.finish();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let spans = loop {
        let (spans, whole) = doc.highlights_soon(&mut reg, shown.clone(), &|_| true);
        if whole {
            break spans;
        }
        assert!(std::time::Instant::now() < until, "it never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(doc.trees() > trees);
    let config = reg.builtin("markdown").unwrap();
    let mut fresh = DocSyntax::new(&mut reg, config);
    fresh.set_text(new);
    assert_eq!(spans, fresh.highlights(&mut reg, shown, &|_| true));
}

/// The paragraphs of a long note are injections: more than a few are not
/// waited for either, and all of them get their colours.
#[test]
fn many_injections_are_not_waited_for() {
    let mut reg = Registry::new();
    let config = reg.builtin("markdown").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    let part = "Some *text* with `code`, and **more** of it.\n\n";
    let text = part.repeat(crate::syntax::SHORT / part.len() + 1);
    doc.set_text(text.clone());
    let shown = 0..20_000;
    let (first, whole) = doc.highlights_soon(&mut reg, shown.clone(), &|_| true);
    // those at the start are there at once
    assert!(!whole && !first.is_empty());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let spans = loop {
        let (spans, whole) = doc.highlights_soon(&mut reg, shown.clone(), &|_| true);
        if whole {
            break spans;
        }
        assert!(std::time::Instant::now() < until, "they never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let mut fresh = DocSyntax::new(&mut reg, config);
    fresh.set_text(text);
    assert_eq!(spans, fresh.highlights(&mut reg, shown, &|_| true));
}

/// What is injected keeps its colours when the text before it is edited.
#[test]
fn injected_text_moves_along() {
    let mut reg = Registry::new();
    let config = reg.builtin("html").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let text = "<p>x</p><script>let a = 1;</script><p>y</p>".to_string();
    doc.set_text(text.clone());
    doc.highlights(&mut reg, 0..text.len(), &|_| true);
    for (from, to) in [("<p>x", "<p>long"), ("a = 1", "bc = 'd'"), ("y", "z")] {
        let new = doc.text().replacen(from, to, 1);
        doc.set_text(new.clone());
        let spans = doc.highlights(&mut reg, 0..new.len(), &|_| true);
        let config = reg.builtin("html").unwrap();
        let mut fresh = DocSyntax::new(&mut reg, config);
        fresh.set_text(new.clone());
        assert_eq!(spans, fresh.highlights(&mut reg, 0..new.len(), &|_| true));
    }
}

/// Correct code of each language beyond Notepad++, by its grammar, and how
/// parts of it are captured.
#[allow(clippy::type_complexity)]
const MODERN: &[(&str, &str, &[(&str, &str)])] = &[
    (
        "astro",
        r##"---
const a = 1;
---
<h1 class="x">{a}</h1>
<style>
h1 { color: red; }
</style>
"##,
        &[("red", ""), ("const", "keyword"), ("h1", "tag")],
    ),
    (
        "bicep",
        r##"param location string = 'west'
resource sa 'Microsoft.Storage/storageAccounts@2022-09-01' = {
  name: 'x'
  location: location
}
"##,
        &[("param", "keyword")],
    ),
    (
        "clojure",
        r##"(ns demo.core)
(defn greet "Says hi" [name]
  (str "hi " name 42))
"##,
        &[("defn", "keyword"), ("42", "number")],
    ),
    (
        "dockerfile",
        r##"FROM rust:1 AS build
WORKDIR /app
COPY . .
RUN cargo build --release && echo "done"
CMD ["app"]
"##,
        &[("FROM", "keyword"), ("echo", "function")],
    ),
    (
        "elm",
        r##"module Main exposing (main)

import Html

main : Html.Html msg
main =
    Html.text "hi"
"##,
        &[("module", "")],
    ),
    (
        "fish",
        r##"function hi
  set -l name $argv[1]
  if test -n "$name"
    echo "hi $name"
  end
end
"##,
        &[("function", "keyword")],
    ),
    (
        "fsharp",
        r##"module Demo

let add x y = x + y

[<EntryPoint>]
let main argv =
    printfn "%d" (add 1 2)
    0
"##,
        &[("let", "keyword")],
    ),
    (
        "gleam",
        r##"import gleam/io

pub fn main() {
  let x = 1 + 2
  io.println("hi")
}
"##,
        &[("pub", "keyword")],
    ),
    (
        "glsl",
        r##"#version 450
layout(location = 0) in vec3 pos;
void main() {
  gl_Position = vec4(pos, 1.0);
}
"##,
        &[("void", "type")],
    ),
    (
        "graphql",
        r##"type User {
  id: ID!
  name: String
}
query Q($id: ID!) {
  user(id: $id) { name }
}
"##,
        &[("type", "keyword"), ("User", "type")],
    ),
    (
        "groovy",
        r##"plugins {
  id "java"
}
def x = 1
class A {
  int f(int a) { return a + 1 }
}
"##,
        &[("def", "keyword")],
    ),
    (
        "hcl",
        r##"resource "aws_s3_bucket" "b" {
  bucket = "x-${var.name}"
  count  = 2
}
"##,
        &[("2", "number")],
    ),
    (
        "julia",
        r##"module Demo
function f(x::Int)
    return x + 1
end
println("hi $(f(1))")
end
"##,
        &[("function", "keyword")],
    ),
    (
        "kotlin",
        r##"package a

import b.C

data class P(val x: Int)

fun main() {
    val p = P(1)
    println("hi ${p.x}")
}
"##,
        &[("fun", "keyword"), ("main", "function"), ("Int", "type")],
    ),
    (
        "less",
        r##"@c: #fff;
.a {
  color: @c;
  .b { width: 10px; }
}
"##,
        &[("@c", ""), ("color", "property")],
    ),
    (
        "nix",
        r##"{ pkgs ? import <nixpkgs> {} }:
let x = 1; in
pkgs.mkShell { buildInputs = [ pkgs.hello ]; name = "a"; }
"##,
        &[("let", "keyword")],
    ),
    (
        "odin",
        r##"package main

import "core:fmt"

main :: proc() {
	x := 1
	fmt.println("hi", x)
}
"##,
        &[("proc", "keyword")],
    ),
    (
        "prisma",
        r##"model User {
  id    Int     @id @default(autoincrement())
  email String  @unique
}
"##,
        &[("model", "keyword")],
    ),
    (
        "proto",
        r##"syntax = "proto3";
package a.b;
message P {
  string name = 1;
  repeated int32 ids = 2;
}
service S { rpc Get (P) returns (P); }
"##,
        &[("message", "keyword")],
    ),
    (
        "rst",
        r##"Title
=====

Some *emphasis* and ``code``.

.. note:: Hello
"##,
        &[("Title", "")],
    ),
    (
        "scss",
        r##"$c: #fff;
@mixin m($a) { width: $a; }
.a {
  color: $c;
  &:hover { @include m(1px); }
}
"##,
        &[
            ("$c", "variable"),
            ("color", "property"),
            ("@mixin", "keyword"),
        ],
    ),
    (
        "solidity",
        r##"pragma solidity ^0.8.0;
contract A {
  uint256 public x = 1;
  function f(uint256 a) public returns (uint256) { return a + x; }
}
"##,
        &[("contract", "keyword")],
    ),
    (
        "starlark",
        r##"load("@rules_rust//rust:defs.bzl", "rust_library")
rust_library(
    name = "a",
    srcs = glob(["src/**/*.rs"]),
)
def f(x):
    return x + 1
"##,
        &[("def", "keyword")],
    ),
    (
        "svelte",
        r##"<script>
  let n = 1;
</script>

{#if n > 0}
  <button on:click={() => n++}>{n}</button>
{/if}

<style>
  button { color: red; }
</style>
"##,
        &[("let", "keyword"), ("button", "tag"), ("color", "property")],
    ),
    (
        "typst",
        r##"= Title

Some *bold* text with $x + 1$.

#let f(x) = x + 1
#f(2)
"##,
        &[("let", "keyword")],
    ),
    (
        "vue",
        r##"<script setup lang="ts">
const n = ref<number>(1)
</script>

<template>
  <button @click="n++" :class="n">{{ n }}</button>
</template>

<style scoped>
button { color: red; }
</style>
"##,
        &[
            ("const", "keyword"),
            ("button", "tag"),
            ("color", "property"),
        ],
    ),
    (
        "wgsl",
        r##"struct V { @location(0) pos: vec3<f32>, }
@vertex
fn main(v: V) -> @builtin(position) vec4<f32> {
  let a = 1.0;
  return vec4<f32>(v.pos, a);
}
"##,
        &[("struct", "keyword"), ("main", "function")],
    ),
    (
        "dart",
        r##"void main() {
  final x = 1;
  print("hi $x");
}
"##,
        &[("final", "keyword")],
    ),
    (
        "elixir",
        r##"defmodule A do
  def f(x), do: x + 1
end
"##,
        &[("defmodule", "")],
    ),
    (
        "scala",
        r##"object A:
  def f(x: Int): Int = x + 1
"##,
        &[("object", "keyword")],
    ),
    (
        "zig",
        r##"const std = @import("std");
pub fn main() void {
    std.debug.print("hi", .{});
}
"##,
        &[("const", "keyword")],
    ),
    (
        "markdown",
        r##"# Title

Some *emphasis* and `code`.
"##,
        &[("# Title\n", "title")],
    ),
];

#[test]
fn modern_languages_are_highlighted() {
    let mut bad = Vec::new();
    for l in nex_core::lang::LANGUAGES {
        if l.lang_type != nex_core::LangType::EXTERNAL || l.name == "http" {
            continue;
        }
        let Some(g) = grammars::for_npp_language(l, None) else {
            bad.push(format!("{}: no grammar", l.name));
            continue;
        };
        let Some((_, text, parts)) = MODERN.iter().find(|m| m.0 == g.name) else {
            bad.push(format!("{}: no sample", g.name));
            continue;
        };
        let mut reg = Registry::new();
        let config = reg.builtin(g.name).unwrap();
        let mut doc = DocSyntax::new(&mut reg, config);
        doc.set_text(text.to_string());
        let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
        let spans = spans_text(&reg, text, &spans);
        for (part, capture) in *parts {
            if !spans
                .iter()
                .any(|s| s.0 == *part && s.1.starts_with(capture))
            {
                bad.push(format!("{}: {part} is no {capture}: {spans:?}", g.name));
            }
        }
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&(g.language)()).unwrap();
        let tree = parser.parse(text, None).unwrap();
        for e in errors::check(g.name, &tree, text) {
            let near = &text[e.range.clone()];
            bad.push(format!("{}: {near:?}: {}", g.name, e.message()));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Drawing a document does not wait for the grammars of the parts in other
/// languages, nor does the first outline for its query.
#[test]
fn a_part_in_another_language_is_coloured_when_its_grammar_has_loaded() {
    let mut registry = Registry::new();
    let (send, woken) = std::sync::mpsc::channel();
    let send = std::sync::Mutex::new(send);
    registry.set_wake(move || {
        let _ = send.lock().unwrap().send(());
    });
    let config = registry.builtin("html").unwrap();
    let mut doc = DocSyntax::new(&mut registry, config);
    let text = "<p>a</p><script>let x = 1;</script>";
    doc.set_text(text.to_string());
    let script = text.find("let").unwrap()..text.find("</script").unwrap();
    let mut inside = |registry: &mut Registry| {
        let spans = doc.highlights_soon(registry, 0..text.len(), &|_| true).0;
        let of = |s: &&Span| {
            script.contains(&s.start)
                && registry
                    .key(s.key)
                    .is_some_and(|k| k.1.starts_with("keyword"))
        };
        spans.iter().filter(of).count()
    };
    let before = registry.loaded();
    assert_eq!(inside(&mut registry), 0);
    woken
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("woken when ready");
    registry.receive();
    assert!(registry.loaded() > before);
    assert!(inside(&mut registry) > 0);
    let js = registry.builtin("javascript").unwrap();
    assert!(js.outline.get().is_some() && js.runnables.get().is_some());
}

#[test]
fn a_tree_weighs_many_times_its_text() {
    let mut reg = Registry::new();
    let mut weight = |name: &str, text: String| {
        let config = reg.builtin(name).unwrap();
        let mut doc = DocSyntax::new(&mut reg, config);
        let len = text.len();
        doc.set_text(text);
        doc.weight() / len
    };
    // (what was measured, and the text)
    let rust = weight("rust", "fn a(b: u32) -> u32 { b + 1 }\n".repeat(500));
    assert!((30..90).contains(&rust), "{rust}");
    let markdown = weight("markdown", "# A\n\nSome text of it\n\n".repeat(500));
    assert!((40..160).contains(&markdown), "{markdown}");
    assert!(weight("json", format!("\"{}\"", "a".repeat(10_000))) < 5);
}

/// The highlights of parts of what is nested very deep (each operator is a
/// level), or of a crowd of children of one error, are right, and what is
/// looked at for them is near them.
#[test]
fn a_part_of_something_huge_is_highlighted_alone() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config);
    let sum = format!(
        "fn a() {{ let s = 1{}; }}\nfn b() {{}}\n",
        " + 1".repeat(5_000)
    );
    let nested = format!("fn a() {{ {}1{} }}\n", "(".repeat(2_000), ")".repeat(2_000));
    let item = "fn a() { b(1); }\n".repeat(3_000);
    let crowd = format!("{item}fn c() {{ let x = (1 {{\n{item}");
    for (text, crowded) in [(sum, false), (nested, false), (crowd, true)] {
        doc.set_text(text.clone());
        let root = doc.tree().unwrap().root_node();
        assert!(!crowded || (root.is_error() && root.child_count() > 2_000));
        // as many levels of a node as there are around a part at most
        for at in (0..text.len()).step_by(text.len() / 7) {
            let range = at..(at + 60).min(text.len());
            for (node, part) in crate::syntax::pieces_of(root, range.clone()) {
                assert!(range.start <= part.start && part.end <= range.end);
                let mut cursor = node.walk();
                let mut levels = 0;
                while cursor.goto_first_child_for_byte(part.start).is_some() {
                    levels += 1;
                }
                assert!(levels < 700, "{levels} levels at {at}");
                assert!(!node.is_error() || node.child_count() < 2_000);
            }
        }
        for at in (0..text.len()).step_by(text.len() / 7) {
            let range = at..(at + 60).min(text.len());
            let spans = doc.highlights(&mut reg, range.clone(), &|_| true);
            for (i, c) in text[range.clone()].char_indices() {
                let i = at + i;
                let key = spans.iter().find(|s| s.start <= i && i < s.end);
                let name = key.map(|s| reg.key(s.key).unwrap().1.to_string());
                let expected = match c {
                    '1' => "number",
                    '+' => "operator",
                    '(' | ')' | '{' | '}' => "punctuation.bracket",
                    _ => continue,
                };
                assert_eq!(name.as_deref(), Some(expected), "{c} at {i}");
            }
        }
    }
}

#[test]
fn edits_made_during_a_parse_do_not_hold_up_a_deep_tree() {
    let mut reg = Registry::new();
    let config = reg.builtin("rust").unwrap();
    let mut doc = DocSyntax::new(&mut reg, config.clone());
    let head = "fn a() { let s = ";
    doc.begin(format!("{head}1{}; }}\n", " + 1".repeat(60_000)));
    // each edit changes every level of the tree that is being made
    let point = |at: usize| tree_sitter::Point::new(0, at);
    let edits = 300;
    for i in 0..edits {
        let at = head.len() + i;
        let edit = InputEdit {
            start_byte: at,
            old_end_byte: at,
            new_end_byte: at + 1,
            start_position: point(at),
            old_end_position: point(at),
            new_end_position: point(at + 1),
        };
        assert!(doc.edit(&edit, "2"));
    }
    assert!(doc.pending());
    let mut longest = std::time::Duration::ZERO;
    let mut polls = 0;
    while doc.pending() {
        let begun = std::time::Instant::now();
        doc.poll();
        longest = longest.max(begun.elapsed());
        polls += 1;
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    eprintln!("the longest of {polls} took {longest:?}");
    // all of them together take seconds
    assert!(longest.as_millis() < 500, "{longest:?}");
    let mut anew = DocSyntax::new(&mut reg, config);
    anew.set_text(doc.text().to_string());
    let sexp = |d: &DocSyntax| {
        let root = d.tree().unwrap().root_node();
        (root.byte_range(), root.descendant_count(), root.has_error())
    };
    assert_eq!(sexp(&doc), sexp(&anew));
}
