use super::*;

/// The runs of `text` lexed as `lang`: (text, Notepad++ style name), with
/// the runs of the default style left out.
fn lex(lang: &str, text: &str) -> Vec<(String, String)> {
    let lexer = by_name(lang).unwrap_or_else(|| panic!("no lexer {lang}"));
    let mut doc = LexDoc::new(lexer);
    doc.set_text(text.to_string());
    let styles = doc.styles();
    let names = style_names(lexer.name);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < styles.len() {
        let s = styles[i];
        let mut j = i;
        while j < styles.len() && styles[j] == s {
            j += 1;
        }
        let name = names.get(&s).cloned().unwrap_or_else(|| format!("#{s}"));
        let t = text[i..j].to_string();
        if !name.starts_with("DEFAULT") && !t.trim().is_empty() {
            out.push((t.trim().to_string(), name));
        }
        i = j;
    }
    out
}

/// Asserts that `text` lexed as `lang` has each (token, style name).
#[track_caller]
fn check(lang: &str, text: &str, want: &[(&str, &str)]) {
    let got = lex(lang, text);
    for (t, s) in want {
        assert!(
            got.iter().any(|(gt, gs)| gt == t && gs.eq_ignore_ascii_case(s)),
            "{lang}: no {t:?} as {s:?} in {got:#?}"
        );
    }
}

#[test]
fn every_lexer_has_its_notepad_plus_plus_language() {
    let model = roxmltree::Document::parse(LANGS_MODEL).unwrap();
    for l in LEXERS {
        assert!(
            model
                .descendants()
                .any(|n| n.has_tag_name("Language") && n.attribute("name") == Some(l.name)),
            "{} is not in langs.model.xml",
            l.name
        );
        assert!(!style_names(l.name).is_empty(), "{} has no styles", l.name);
    }
    assert_eq!(LEXERS.len(), 41);
}

#[test]
fn every_lexer_handles_odd_text() {
    // nothing panics or loops, whatever the text
    let texts = [
        "",
        "\n",
        "\r\n\r\n",
        "\"unterminated",
        "/* open",
        "{{{{ ((( [[[ <<< ",
        "héllo wörld ✓ 日本\n",
        "#!x\n#include <a>\n'a' \"b\" `c` $d @e %f &g\n\\\n",
        "=begin\n=cut\n<<EOF\nx\nEOF\n",
        ":10010000214601360121470136007EFE09D2190140\n",
        "S1130000285F245F2212226A000424290008237C2A\n",
        "%0E1000000102030405\n",
        "\x1b[31mred\x1b[0m\n",
    ];
    for l in LEXERS {
        for t in texts {
            let mut doc = LexDoc::new(l);
            doc.set_text(t.to_string());
            assert_eq!(doc.styles().len(), t.len(), "{}", l.name);
        }
    }
}

#[test]
fn lexing_again_after_an_edit_gives_the_same_styles() {
    let bases = [
        "Dim x As Integer ' comment\nx = \"string\" & 12\n".repeat(400),
        concat!(
            "# comment \\\n  more\n/* block\n still */ x = 'a' + \"b\\\"\" ; y := 1.5e3\n",
            "%{ \\begin{x} $m$ %}\n<<EOF\nhere\nEOF\nproc p {a} { set x [list $a] }\n",
            "(* nested (* *) *) {pragma} \"\"\"triple\n\"\"\" #[ nim #[ ]# ]#\n",
            "=pod\ndoc\n=cut\nmy $s = q{brace}; s/a/b/g; @x = (1..3);\n",
            ":10010000214601360121470136007EFE09D2190140\nS1130000285F245F2212226A000424290008237C2A\n",
        )
        .repeat(150),
    ];
    let mut failed = Vec::new();
    for l in LEXERS {
        for base in &bases {
            for (at, insert) in [(2, "\"open (* /* {"), (3, "*/ \" }"), (5, "\n=begin\n")] {
                let mut doc = LexDoc::new(l);
                doc.set_text(base.clone());
                let _ = doc.styles();
                let mut edited = base.clone();
                let mut i = base.len() / at;
                while !edited.is_char_boundary(i) {
                    i += 1;
                }
                edited.insert_str(i, insert);
                doc.set_text(edited.clone());
                let incremental = doc.styles();
                let mut fresh = LexDoc::new(l);
                fresh.set_text(edited);
                if incremental != fresh.styles() && !failed.contains(&l.name) {
                    failed.push(l.name);
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn lexes_only_what_is_shown() {
    let text = "x = 1 ' c\n".repeat(100_000);
    let mut doc = LexDoc::new(by_name("vb").unwrap());
    doc.set_text(text);
    let mut reg = Registry::new();
    let spans = doc.highlights(&mut reg, 0..100, &|_| true);
    assert!(!spans.is_empty());
    assert!(doc.lexed_to < 10_000, "{}", doc.lexed_to);
}

#[test]
fn capture_keys_name_the_style() {
    assert_eq!(capture_key("perl", 2), "comment|#2");
    assert_eq!(capture_key("vb", 4), "string|#4");
    assert_eq!(capture_key("vb", 3), "keyword|#3");
    assert_eq!(capture_key("tcl", 3), "number|#3");
}

#[test]
fn basic_family() {
    check(
        "vb",
        "Dim s As String ' note\nIf x Then s = \"a\"\"b\" : #If DEBUG\n",
        &[("Dim", "WORD"), ("' note", "COMMENT"), ("\"a\"\"b\"", "STRING"), ("If", "WORD")],
    );
    check(
        "freebasic",
        "dim as integer i = &hFF ' c\nprint \"x\"\n",
        &[("dim", "KEYWORD1"), ("&hFF", "HEXNUMBER"), ("' c", "COMMENT"), ("\"x\"", "STRING")],
    );
    check(
        "purebasic",
        "Procedure Foo()\n  ; comment\n  x = $FF\nEndProcedure\n",
        &[("Procedure", "KEYWORD1"), ("; comment", "COMMENT"), ("$FF", "HEXNUMBER")],
    );
    check(
        "blitzbasic",
        "Function f()\n; c\nEnd Function\n",
        &[("Function", "KEYWORD1"), ("; c", "COMMENT")],
    );
    check(
        "autoit",
        "#include <File.au3>\n; c\nLocal $x = MsgBox(0, \"t\", @CRLF)\n#cs\nblock\n#ce\nSend(\"{ENTER}\")\n",
        &[
            ("#include", "PREPROCESSOR"),
            ("; c", "COMMENT LINE"),
            ("Local", "INSTRUCTION WORD"),
            ("$x", "VARIABLE"),
            ("MsgBox", "FUNCTION"),
            ("@CRLF", "MACRO"),
            ("{ENTER}", "SENT"),
        ],
    );
    check(
        "hollywood",
        "; c\nFunction p_Main()\n  DebugPrint(\"hi\", #TRUE, $FF)\nEndFunction\n",
        &[("; c", "COMMENT"), ("Function", "KEYWORD"), ("DebugPrint", "CORE API"), ("\"hi\"", "STRING"), ("#TRUE", "CONSTANT")],
    );
}

#[test]
fn scripts() {
    check(
        "asn1",
        "-- c\nFoo DEFINITIONS ::= BEGIN\nx OBJECT IDENTIFIER ::= { iso 3 }\nEND\n",
        &[("-- c", "COMMENT"), ("DEFINITIONS", "KEYWORDS"), ("BEGIN", "KEYWORDS")],
    );
    check(
        "avs",
        "# c\n/* b */\nAviSource(\"a.avi\").Trim(0, 10)\nreturn last\n",
        &[("# c", "LINE COMMENT: #"), ("/* b */", "COMMENT: /* */"), ("\"a.avi\"", "DOUBLE QUOTED STRING"), ("return", "KEYWORD")],
    );
    check(
        "cobol",
        "       IDENTIFICATION DIVISION.\n      * comment\n       PROCEDURE DIVISION.\n           DISPLAY \"HI\".\n",
        &[("* comment", "COMMENT LINE"), ("\"HI\"", "STRING"), ("DIVISION", "DECLARATION"), ("DISPLAY", "INSTRUCTION WORD")],
    );
    check("csound", "; c\ninstr 1\naout oscil 1, 440\nendin\n", &[("; c", "COMMENT"), ("oscil", "OPCODE"), ("aout", "A-RATE VARIABLE")]);
    check("forth", "\\ c\n: sq ( n -- n ) dup * ;\n", &[("\\ c", "COMMENT"), ("( n -- n )", "ML COMMENT"), ("dup", "KEYWORDS")]);
    check("inno", "[Setup]\nAppName=My\n; c\n[Code]\n{ c }\nprocedure X; begin end;\n", &[("[Setup]", "SECTION"), ("AppName", "KEYWORD"), ("; c", "COMMENT"), ("{ c }", "COMMENT PASCAL"), ("procedure", "KEYWORD PASCAL")]);
    check("kix", "; c\n$x = @date\nif $x = 1 endif\n", &[("; c", "COMMENT"), ("$x", "VAR"), ("@date", "MACRO"), ("if", "INSTRUCTION WORD")]);
    check("mmixal", "Main LDA $1,Data % c\n", &[("Main", "LABEL"), ("LDA", "VALID OPCODE")]);
    check("nncrontab", "\\ c\n#( task\n)#\n", &[("\\ c", "COMMENT"), ("#( task", "TASK START/END")]);
    check("postscript", "%!PS\n/x 10 def (text) show\n", &[("/x", "LITERAL"), ("10", "NUMBER"), ("def", "INSTRUCTION"), ("(text)", "TEXT")]);
}

