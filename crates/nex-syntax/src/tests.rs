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
    let text = "# Title\n\nSome *em* text\n\n```rust\nfn x() {}\n```\n";
    doc.set_text(text.into());
    let spans = doc.highlights(&mut reg, 0..text.len(), &|_| true);
    let got = spans_text(&reg, text, &spans);
    assert!(
        got.iter()
            .any(|(t, c)| *t == "fn" && c.starts_with("keyword")),
        "{got:?}"
    );
    assert!(got.iter().any(|(_, c)| c.starts_with("title")), "{got:?}");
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
