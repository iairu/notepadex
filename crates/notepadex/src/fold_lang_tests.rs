//! Tests of per-language folding: each language's blocks, as (header
//! line, last line) pairs.

use crate::fold::levels_of;
use nex_core::LangType;

/// Each fold: (header line, last line).
fn folds(lang: LangType, text: &str) -> Vec<(usize, usize)> {
    let lv = levels_of(lang, text);
    (0..lv.level.len())
        .filter(|&l| lv.is_header(l))
        .map(|l| (l, lv.last_child(l)))
        .collect()
}

#[test]
fn c_comments_regions_and_preprocessor() {
    let src = "\
/*
 * Licence
 */
// one
// two
#ifdef X
#define Y {
#endif
#pragma region Helpers
int f() {
    return '}';
}
#pragma endregion
char *s = \"{\";
";
    assert_eq!(
        folds(LangType::CPP, src),
        [(0, 2), (3, 4), (5, 7), (8, 12), (9, 11)]
    );
}

#[test]
fn csharp_and_js_regions() {
    let cs = "#region Fields\nint a;\nint b;\n#endregion\n";
    assert_eq!(folds(LangType::CS, cs), [(0, 3)]);
    let js = "//#region setup\nlet a = `{\n`;\n//#endregion\nfunction f() {\n}\n";
    assert_eq!(folds(LangType::JAVASCRIPT, js), [(0, 3), (4, 5)]);
    // a comment that only mentions a region is no marker
    let not = "// regional settings\nint x;\n";
    assert!(folds(LangType::C, not).is_empty());
}

#[test]
fn rust_nested_comments_raw_strings_lifetimes() {
    let src = "fn f<'a>(x: &'a str) {\n    /* a /* b */\n    c */\n    let s = r#\"{\n\"#;\n}\n";
    assert_eq!(folds(LangType::RUST, src), [(0, 5), (1, 2)]);
}

#[test]
fn json_brackets() {
    let src = "{\n  \"a\": [\n    1,\n    2\n  ]\n}\n";
    assert_eq!(folds(LangType::JSON, src), [(0, 5), (1, 4)]);
}

#[test]
fn pascal() {
    let src = "\
type
  TFwd = class;
  TFoo = class(TBase)
    x: Integer;
  end;
  TRec = record
    case Integer of
      0: (a: Byte);
  end;
{$REGION 'Impl'}
procedure P;
begin
  repeat
    try
      X;
    finally
      Y;
    end;
  until Done;
end;
{$ENDREGION}
";
    assert_eq!(
        folds(LangType::PASCAL, src),
        [(2, 4), (5, 8), (9, 20), (11, 19), (12, 18), (13, 17)]
    );
}

#[test]
fn ruby() {
    let src = "\
class Foo
  def bar(x)
    return 1 if x
    while y do
      z
    end
    [1, 2].each do |i|
      puts i
    end
  end

  def baz = 42

  def qux
    {a: 1,
     end: 2}
  end
end
=begin
doc
=end
";
    assert_eq!(
        folds(LangType::RUBY, src),
        [
            (0, 17),
            (1, 9),
            (3, 5),
            (6, 8),
            (13, 16),
            (14, 15),
            (18, 20)
        ]
    );
}

#[test]
fn lua() {
    let src = "\
local function f(t)
  for i = 1, #t do
    if t[i] then
      print(i)
    end
  end
  repeat x() until y
  return {
    a = 1,
  }
end
--[[
long comment
]]
";
    assert_eq!(
        folds(LangType::LUA, src),
        [(0, 10), (1, 5), (2, 4), (7, 9), (11, 13)]
    );
}

#[test]
fn sql() {
    let src = "\
CREATE PROCEDURE p AS
BEGIN
  IF x > 1 THEN
    SELECT CASE WHEN a THEN 1
                ELSE 2 END;
  END IF;
  BEGIN TRANSACTION;
  WHILE i < 3 LOOP
    i := i + 1;
  END LOOP;
END;
CREATE TABLE t (
  id INT
);
";
    assert_eq!(
        folds(LangType::SQL, src),
        [(1, 10), (2, 5), (3, 4), (7, 9), (11, 13)]
    );
}

#[test]
fn tsql_if_begin() {
    let src = "IF @a = 1\nBEGIN\n  PRINT 'x'\nEND\n";
    assert_eq!(folds(LangType::MSSQL, src), [(1, 3)]);
}

#[test]
fn vb() {
    let src = "\
#Region \"Main\"
Public Class Foo
    Public Property Name As String
    Private Sub Bar()
        If x Then y = 1
        If a Then
            For i = 1 To 3
            Next
        End If
    End Sub
    Public ReadOnly Property Size() As Integer
        Get
            Return 1
        End Get
    End Property
End Class
#End Region
";
    assert_eq!(
        folds(LangType::VB, src),
        [(0, 16), (1, 15), (3, 9), (5, 8), (6, 7), (10, 14), (11, 13)]
    );
}

#[test]
fn autoit_and_purebasic() {
    let au3 = "#cs\nnotes\n#ce\nFunc F()\n  If $a Then\n  EndIf\nEndFunc\n";
    assert_eq!(folds(LangType::AU3, au3), [(0, 2), (3, 6), (4, 5)]);
    let pb = "Procedure.i F()\n  Repeat\n    x + 1\n  ForEver\nEndProcedure\n";
    assert_eq!(folds(LangType::PUREBASIC, pb), [(0, 4), (1, 3)]);
}

#[test]
fn shell() {
    let src = "\
f() {
  if [ \"$1\" ]; then
    echo if fi
    cat <<EOF
done
EOF
  fi
  for x in a b; do
    case $x in
      a) ;;
    esac
  done
}
";
    assert_eq!(
        folds(LangType::BASH, src),
        [(0, 12), (1, 6), (7, 11), (8, 10)]
    );
}

#[test]
fn ada_and_vhdl() {
    let ada = "\
procedure Main (A : Integer; B : Integer) is
   X : Integer;
begin
   if A > B then
      null;
   end if;
end Main;
";
    assert_eq!(folds(LangType::ADA, ada), [(0, 6), (3, 5)]);
    let vhdl = "\
entity e is
end entity;
architecture rtl of e is
begin
  p: process (clk)
  begin
    case s is
      when others => null;
    end case;
  end process;
  g: for i in 0 to 3 generate
  end generate;
end architecture;
";
    assert_eq!(
        folds(LangType::VHDL, vhdl),
        [(0, 1), (2, 12), (4, 9), (6, 8), (10, 11)]
    );
}

#[test]
fn verilog_matlab_erlang() {
    let v = "module m;\n  extern function f();\n  always begin\n  end\nendmodule\n";
    assert_eq!(folds(LangType::VERILOG, v), [(0, 4), (2, 3)]);
    let m = "function y = f(x)\n  if x\n    y = x(end);\n  end\nend\n";
    assert_eq!(folds(LangType::MATLAB, m), [(0, 4), (1, 3)]);
    let e = "f(X) ->\n  case X of\n    1 -> fun g/1\n  end.\n";
    assert_eq!(folds(LangType::ERLANG, e), [(1, 3)]);
}

#[test]
fn fortran() {
    let free = "\
program p
  integer :: i
  do i = 1, 3
    if (i > 1) print *, i
    if (i > 2) then
    end if
  end do
contains
  real(8) function f(x)
  end function
end program
";
    assert_eq!(
        folds(LangType::FORTRAN, free),
        [(0, 10), (2, 6), (4, 5), (8, 9)]
    );
    let fixed = "      PROGRAM P\nC     a comment\n      DO 10 I = 1,\n     &  3\n   10 CONTINUE\n      END\n";
    assert_eq!(folds(LangType::FORTRAN_77, fixed), [(0, 5), (2, 4)]);
}

#[test]
fn cmake_make_nsis_tex() {
    let cm = "if(A)\n  message(\"if(\")\nendif()\n";
    assert_eq!(folds(LangType::CMAKE, cm), [(0, 2)]);
    let mk = "ifeq ($(A),1)\nall: x\n\tcc x\n\tld x\nendif\n";
    assert_eq!(folds(LangType::MAKEFILE, mk), [(0, 4), (1, 3)]);
    let ns = "Section \"A\"\n  ${If} $0 == 1\n  ${EndIf}\nSectionEnd\n";
    assert_eq!(folds(LangType::NSIS, ns), [(0, 3), (1, 2)]);
    let tex =
        "\\begin{document}\n\\begin{itemize}\n\\item 100\\%\n\\end{itemize}\n\\end{document}\n";
    assert_eq!(folds(LangType::LATEX, tex), [(0, 4), (1, 3)]);
}

#[test]
fn sections() {
    let ini = "; top\n[a]\nx=1\n\n[b]\ny=2\n";
    assert_eq!(folds(LangType::INI, ini), [(1, 2), (4, 5)]);
    let toml = "[a]\nx = [\n  [1],\n]\n[b]\ny = 1\n";
    assert_eq!(folds(LangType::TOML, toml), [(0, 3), (1, 3), (4, 5)]);
    let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
    assert_eq!(folds(LangType::DIFF, diff), [(0, 5), (1, 5), (3, 5)]);
    let inno = "[Setup]\nAppName=x\n[Code]\nprocedure P;\nbegin\nend;\n";
    assert_eq!(folds(LangType::INNO, inno), [(0, 1), (2, 5), (4, 5)]);
}

#[test]
fn python_regions_docstrings_and_comments() {
    let src = "\
\"\"\"Module
docs.
\"\"\"
# region helpers
def f():
    # one
    # two
    return 1
# endregion
";
    assert_eq!(
        folds(LangType::PYTHON, src),
        [(0, 2), (3, 8), (4, 7), (5, 6)]
    );
}

#[test]
fn html_scripts_and_regions() {
    let src = "\
<html>
<!-- #region head -->
<head>
<script>
function f() {
  if (a < b) {}
}
</script>
</head>
<!-- #endregion -->
<?php if ($x) { ?>
<p>x</p>
<?php } ?>
</html>
";
    assert_eq!(
        folds(LangType::HTML, src),
        [(0, 13), (1, 9), (2, 8), (3, 7), (4, 6), (10, 12)]
    );
}

#[test]
fn markdown_tasks_do_not_fold() {
    let md = |text: &str| {
        let doc = nex_core::Document::from_bytes(text.as_bytes());
        let lang = nex_core::lang::LANGUAGES
            .iter()
            .find(|l| l.name == "markdown")
            .unwrap();
        let lv = crate::fold::levels(&doc, lang, None);
        // a text in one piece folds the same
        assert_eq!(lv, crate::fold::levels_in(lang, None, text));
        (0..lv.level.len())
            .filter(|&l| lv.is_header(l))
            .map(|l| (l, lv.last_child(l)))
            .collect::<Vec<_>>()
    };
    let none: [(usize, usize); 0] = [];
    for text in [
        "- [ ] a\n  - [x] b\n    - [ ] c\n- [ ] d",
        "[ ] a\n    [x] b\n\n\t\t[ ] c\n",
        // what is written under a task, code as well
        "# Tasks\n1. [ ] a\n   more\n     - b\n   ```\n   x\n     y\n   ```\nend",
        // they make no fold of the line above them
        "- a\n  - [ ] b\n  - [ ] c\n- d",
    ] {
        assert_eq!(md(text), none, "{text}");
    }
    // other items fold as before, with the tasks in them
    assert_eq!(md("- a\n  - b\n- [x](c)\n  d"), [(0, 1), (2, 3)]);
    assert_eq!(md("- a\n  - [ ] b\n  - c\n\n  - [ ] d\n- e"), [(0, 4)]);
    assert_eq!(md("- a\n  - b\n    - c\n  - [ ] d\n- e"), [(0, 3), (1, 2)]);
    assert_eq!(md("- a\n  - b\n- [ ] c\n  - [ ] d\n- e"), [(0, 1)]);
    // in a code block they are text
    assert_eq!(md("```\n[ ] a\n  b\n```"), [(1, 2)]);
}
