//! What the engine says about real code. The samples of `CORRECT` hold what
//! is easily taken for a mistake; they must not be marked.

use super::*;

struct Doc {
    engine: Engine,
    dir: PathBuf,
    path: PathBuf,
    /// Where `‸` was.
    at: (u32, u32),
}

impl Doc {
    /// `files` are written to a folder; the last one is the document.
    fn new(language: &str, files: &[(&str, &str)]) -> Doc {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nex-built-in-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // spelled as in the messages: on Windows without the `\\?\`
        let dir = path_from_uri(&path_to_uri(&dir.canonicalize().unwrap())).unwrap();
        let mut engine = Engine::new(Box::new(|_| ()), None);
        engine.project.root = dir.clone();
        let mut at = (0, 0);
        let mut path = PathBuf::new();
        for (name, text) in files {
            path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let clean = text.replace('‸', "");
            if let Some(i) = text.find('‸') {
                let before = &text[..i];
                let line = before.matches('\n').count() as u32;
                let column = before.rsplit('\n').next().unwrap().encode_utf16().count() as u32;
                at = (line, column);
            }
            std::fs::write(&path, &clean).unwrap();
            engine.pending = HashMap::from([(path.clone(), (language.to_string(), clean))]);
        }
        Doc {
            engine,
            dir,
            path,
            at,
        }
    }

    fn one(language: &str, text: &str) -> Doc {
        Doc::new(language, &[("test.x", text)])
    }

    fn ask(&mut self, method: &str, more: Value) -> Value {
        let mut params = json!({"textDocument": {"uri": path_to_uri(&self.path)},
            "position": {"line": self.at.0, "character": self.at.1}});
        for (k, v) in more.as_object().into_iter().flatten() {
            params[k] = v.clone();
        }
        self.engine
            .document_request(&format!("textDocument/{method}"), &params)
            .expect("a known method")
    }

    /// `line: message`, lines counted from 1.
    fn problems(&mut self) -> Vec<String> {
        let path = self.path.clone();
        self.engine
            .diagnostics(&path)
            .iter()
            .map(|d| {
                let line = d["range"]["start"]["line"].as_u64().unwrap() + 1;
                format!("{line}: {}", d["message"].as_str().unwrap())
            })
            .collect()
    }

    fn labels(&mut self) -> Vec<String> {
        self.ask("completion", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["label"].as_str().unwrap().to_string())
            .collect()
    }

    fn hover(&mut self) -> String {
        self.ask("hover", json!({}))["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// `file:line:column` of the definition, lines counted from 1.
    fn definition(&mut self) -> String {
        let v = self.ask("definition", json!({}));
        let Some(uri) = v[0]["uri"].as_str() else {
            return String::new();
        };
        let start = &v[0]["range"]["start"];
        let file = path_from_uri(uri).unwrap();
        let file = file
            .strip_prefix(&self.dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let line = start["line"].as_u64().unwrap() + 1;
        format!("{file}:{line}:{}", start["character"])
    }

    fn outline(&mut self) -> String {
        fn write(v: &Value, out: &mut String) {
            for (i, s) in v.as_array().unwrap().iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                out.push_str(s["name"].as_str().unwrap());
                if !s["children"].as_array().unwrap().is_empty() {
                    out.push('(');
                    write(&s["children"], out);
                    out.push(')');
                }
            }
        }
        let mut out = String::new();
        write(&self.ask("documentSymbol", json!({})), &mut out);
        out
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn every_language_compiles_and_its_data_is_read() {
    let mut entries = 0;
    for name in languages() {
        assert!(nex_core::lang::by_name(name).is_some(), "{name}");
        let l = spec::lang(name, None).unwrap();
        for e in &l.entries {
            assert!(!e.name.is_empty(), "{name}: {e:?}");
            assert!(!e.doc.is_empty(), "{name}: no documentation for {}", e.name);
            assert!(
                [
                    "keyword",
                    "function",
                    "command",
                    "opcode",
                    "macro",
                    "constant",
                    "variable",
                    "directive",
                    "key",
                    "property",
                    "section",
                    "type",
                    "snippet",
                    "event",
                    "operator"
                ]
                .contains(&e.group.as_str()),
                "{name}: group {}",
                e.group
            );
        }
        entries += l.entries.len();
    }
    assert!(entries > 2500, "{entries}");
}

/// Nothing in an empty file, a half line or random text makes it stop.
#[test]
fn odd_text_is_survived() {
    for name in languages() {
        for text in [
            "",
            "\n",
            "\r\n\r\n",
            "\"",
            "'",
            "(((((",
            "[",
            "[x",
            "ä‸ö",
            "\u{1F600}\"\n{{",
            ":",
            "::",
            "$",
            "%",
            "#",
            "\0\0",
            "if\nif\nend\nend\nend",
            "} ) ]",
            "@@ -1 +1 @@",
            ":1",
            "S1",
            "%",
            "/*",
            "a=\\",
            "* * * * * x",
        ] {
            let mut d = Doc::one(name, text);
            for line in 0..3 {
                for column in 0..4 {
                    d.at = (line, column);
                    d.problems();
                    d.labels();
                    d.hover();
                    d.definition();
                    d.ask("signatureHelp", json!({}));
                    d.ask("references", json!({}));
                }
            }
            d.outline();
        }
    }
}

const CORRECT: &[(&str, &str)] = &[
    ("autoit", r#"#include-once
#cs
 If this is "not code
#ce
#Region ;**** Directives
#AutoIt3Wrapper_Icon=x.ico
#EndRegion
Global Const $A = "it's", $B = 'say "x"', $C[2] = [1, 2]
Global $long = "a" & _
    "b" ; a comment "
Func _Do(Const ByRef $x, $y = Default)
    If $x Then Return $y
    If $x = 1 And _
            $y = 2 Then
        Return SetError(1, 0, "" & $x)
    ElseIf $y Then
        ;
    Else
        Do
            $y += 1
        Until $y > 3
    EndIf
    Switch $x
        Case 1 To 3
            ContinueCase
        Case Else
    EndSwitch
    Select
        Case $x = 2
    EndSelect
    For $i = 1 To 3 Step 2
        While 1
            ExitLoop
        WEnd
    Next
    With $x
        .y = 1
    EndWith
EndFunc   ;==>_Do
_Do($A, _
    $B)
"#),
    ("batch", r#"@echo off & setlocal enabledelayedexpansion
rem it's "fine (
:: also ( fine "
set "x=1" & set /a y=1+(2*3)
set z=unbalanced"
if "%x%"=="1" (echo yes) else (echo no)
if not exist "a b" (
  echo it is ^( here
  call :sub "a" & goto :eof
) else if defined x (
  for /f "tokens=1,2 delims=()" %%a in ('dir /b "*.txt"') do (
    echo %%~na !x!
  )
)
goto next
:next
echo :) smile
echo 50%% done
goto %x%
goto end
:sub  comment here
echo %~1 %*
exit /b 0
:end
"#),
    ("vb", r#"Option Explicit
Private Declare PtrSafe Function GetTick Lib "kernel32" () As Long
Private mName As String ' it's a comment "
Public Type Point
    X As Long
    Y As Long
End Type
Public Property Get Name() As String
    Name = mName & "a ""quoted"" text"
End Property
Public Property Let Name(ByVal v As String)
    mName = v
End Property
Sub Main()
    Dim a, b As Long: a = 1
    If a = 1 Then b = 2 Else b = 3
    If a = 1 Then
        Exit Sub
    ElseIf b = 2 Then
    Else
        Do While a < 10: a = a + 1: Loop
    End If
    Select Case a
        Case 1, 2
        Case Is > 3
        Case Else
    End Select
    With x
        .y = Foo(1, _
            2)
    End With
    For Each c In d
        If c Then Exit For
    Next c
    On Error GoTo Oops
    Exit Sub
Oops:
    MsgBox Err.Description
End Sub
Function Foo(a, b)
    While True
    Wend
End Function
"#),
    ("vb", r#"Imports System
Namespace A.B
    Public MustInherit Class Shape
        Implements IDisposable
        Public Property Size As Integer
        Public Property Other As Integer
            Get
                Return 1
            End Get
            Set(value As Integer)
            End Set
        End Property
        Public MustOverride Sub Draw()
        Public Event Changed As EventHandler
        <Obsolete("no")> Public Shared Async Function Go(Of T)(x As T) As Task(Of T)
            Dim f = Sub(y) Console.WriteLine(y)
            Dim g = Function(y)
                        Return y + 1
                    End Function
            Run(Sub()
                    Go(1)
                End Sub)
            Try
                Using s = New Thing()
                End Using
            Catch ex As Exception When ex IsNot Nothing
            Finally
            End Try
            If x Is Nothing Then Return Nothing
            #If DEBUG Then
            #Else
            #End If
        End Function
    End Class
    Interface IThing
        Sub Draw()
        Function Size() As Integer
    End Interface
    Module M
        Enum E
            A = 1
        End Enum
    End Module
End Namespace
"#),
    ("nsis", r#"!include "MUI2.nsh"
!define VERSION "1.0" ; it's
!ifdef X | Y
!else ifndef Z
!endif
Name "My ${VERSION} $\"x$\""
/* a block
 " */
# comment 'x
Var /GLOBAL dir
!macro Do UN a b
  Function ${UN}Thing
    ${If} ${a} == 1
    ${EndIf}
  FunctionEnd
!macroend
!insertmacro Do "" 1 2
Section "Main $(name)" SecMain
  SetOutPath $INSTDIR
  File /r /x "*.pdb" "a\*.*"
  WriteRegStr HKLM "Software\X" "a" 'he said "hi"'
  IfFileExists "$INSTDIR\x.exe" yes no
  yes:
    DetailPrint "a very long \
      text"
    Goto done
  no:
  done:
  ${If} $0 == 1
  ${OrIf} $1 != 2
    Call Helper
  ${Else}
    MessageBox MB_YESNO "x?" IDYES +2
    Abort
  ${EndIf}
  ${For} $R1 1 5
  ${Next}
SectionEnd
SectionGroup /e "Group"
  Section /o "un.Two"
  SectionEnd
SectionGroupEnd
Function Helper
FunctionEnd
Function .onInit
FunctionEnd
"#),
    ("inno", r#"; it's a comment
#define MyApp "App"
#ifdef X
  #define Y 1
#else
#endif
[Setup]
AppName={#MyApp}
AppVersion=1.5
AppId={{12345678-1234}
DefaultDirName={autopf}\{#MyApp}
[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
[Tasks]
Name: "desktopicon"; Description: "Make ""an"" icon"; Flags: unchecked
[Files]
Source: "a.exe"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs; Check: IsOk
[Icons]
Name: "{group}\App"; Filename: "{app}\a.exe"; Tasks: desktopicon
[Code]
type
  TPoint = record
    X, Y: Integer;
  end;
var
  Page: TWizardPage;
function IsOk: Boolean;
var
  I: Integer;
begin
  { a comment 'x }
  (* begin *)
  Result := True; // it's
  case I of
    1: begin
      Log('begin ''x''');
    end;
  else
    I := 2;
  end;
  try
    repeat
    until True;
  except
  finally
  end;
end;
"#),
    ("tcl", r#"#!/usr/bin/env tclsh
package require Tcl 8.5
# it's a comment with a \{ brace
proc greet {name {greeting "Hello"}} {
    puts "$greeting, $name! [string length "x y"]"
    if {$name eq "a b"} { return } elseif {1} {
        set y [expr {$x + 1}]
    } else {
    }
    switch -- $name {
        a { puts 1 }
        default { puts "\{" }
    }
    foreach {a b} {1 2 3 4} { puts $a }
    regexp {^[a-z]\{2\}$} $name
    return "a long
string"
}
namespace eval ::x::y {
    variable v 1
    proc z args {}
}
greet World; greet "it's"
"#),
    ("ini", "; it's\n[a]\nx=1\ny = \"open\n[b]\nx=2\nno value\n[Section with spaces]\n# x\n"),
    ("props", "# it's\na.b=1\na.c: 2\nlong=one,\\\n  two\nempty=\n! x\nkey value\n"),
    ("registry", "Windows Registry Editor Version 5.00\n\n; it's\n[HKEY_CURRENT_USER\\Software\\X]\n@=\"a \\\"b\\\" c:\\\\d\"\n\"a\"=dword:0000001f\n\"b\"=hex:01,02,\\\n  03,ff\n\"c\"=-\n\"d]\"=hex(b):01,00,00,00,00,00,00,00\n[-HKEY_LOCAL_MACHINE\\SOFTWARE\\[y]]\n"),
    ("rc", r#"#include <windows.h>
#include "resource.h"
#define IDS_A 1
#ifdef X
#endif
IDD_MAIN DIALOGEX 0, 0, 100, 100
STYLE DS_MODALFRAME | WS_CAPTION
CAPTION "it's ""x"""
FONT 8, "MS Shell Dlg"
BEGIN
    LTEXT "a", IDC_STATIC, 1, 2, 3, 4 // comment "
    CONTROL "", 1, "x", 0,
        1, 2, 3, 4
END
STRINGTABLE { IDS_A "a" }
IDR_MENU MENU
BEGIN
    POPUP "&File"
    BEGIN
        MENUITEM "x\t", 1
    END
END
"#),
    ("sas", r#"* it's a comment;
/* "also */
options nocenter;
%let x = O'Neil;
%macro go(n, m=2);
  %do i = 1 %to &n;
    %if &i = 1 %then %do; %put one; %end;
    %else %put it&i;
  %end;
%mend go;
data a(keep=x);
  set b; by x;
  if x = 1 then do; y = 2; end;
  else if x = 2 then do;
    y = 'don''t';
  end;
  do i = 1 to 3; output; end;
  select (x); when (1) y = 1; otherwise do; y = 3; end; end;
  do while (x < 3); x + 1; end;
run;
data c; input x $; datalines;
it's "raw
;
run;
proc sql; select * from a; quit;
%go(2)
"#),
    ("postscript", "%!PS-Adobe-3.0\n/box { % it's (\n  newpath 0 0 moveto (a \\( (b) c) show\n} bind def\n/x 12 def\n<< /PageSize [1 2] >> setpagedevice\nx 1 gt { box } { x } ifelse\n<48656c> show\nshowpage\n"),
    ("spice", "a title: it's \"x\n* comment\nR1 a b 10k\n.subckt amp in out params: g=1\nX1 in out other\n.ends amp\n.model D1N D(Is=1n)\n.param x={1+2}\n.tran 1u 1m\n.control\nrun\n.endc\n.end\n"),
    ("csound", "<CsoundSynthesizer>\n<CsInstruments>\nsr = 44100\nksmps = 32\n#define A(x) #oscil($x)#\ngaRev init 0\nopcode Foo, a, ak\nain, kx xin\nxout ain*kx\nendop\ninstr 1, 2 ; it's \"x\nk1 linseg 0, .1, 1\nif (k1 > 0) then\na1 oscil k1, 440, 1\nendif\nkgoto next\nnext:\nouts a1, a1\nendin\n</CsInstruments>\n<CsScore>\nf1 0 1024 10 1\ni1 0 1\ne\n</CsScore>\n</CsoundSynthesizer>\n"),
    ("freebasic", r#"' it's
#include once "fbgfx.bi"
/' nested /' x '/ " '/
#macro m(a)
  if a then
#endmacro
Type P
    As Integer x, y
    Declare Constructor(a As Integer)
    Declare Sub go()
End Type
Constructor P(a As Integer)
End Constructor
Sub P.go()
End Sub
Private Function f(ByVal a As Integer = 1, b As String) As Integer
    Dim As Integer i, j
    If a = 1 Then Return 2
    If a = 2 Then
        Exit Function
    ElseIf a = 3 Then
    Else
    End If
    For i As Integer = 1 To 2: Next
    Do: Loop Until 1
    While 0: Wend
    Select Case a
    Case 1
    End Select
    Print "a ""b"" \"; a
    Return 0
End Function
"#),
    ("purebasic", r#"; it's
EnableExplicit
XIncludeFile "x.pbi"
Enumeration
  #A
  #B = 5
EndEnumeration
Structure P
  x.i
EndStructure
Macro Do(a)
  If a
EndMacro
Global NewList l.P(), a$ = "it's \"
Procedure.i Foo(*p.P, b$ = "")
  If b$ = "" : ProcedureReturn 1 : EndIf
  If a$ = "x"
  ElseIf a$ = ~"a\"b"
  Else
  EndIf
  Select b$
    Case "a", "b"
    Default
  EndSelect
  Repeat
  Until 1
  Repeat : ForEver
  ForEach l() : Next
  With *p
    \x = 'a'
  EndWith
EndProcedure
CompilerIf #PB_Compiler_OS = 1
CompilerElse
CompilerEndIf
"#),
    ("blitzbasic", "; it's\nInclude \"a.bb\"\nType P\n Field x,y#\nEnd Type\nFunction Go$(a, b$=\"x\\\")\n If a Then Return \"1\"\n If a = 1 Then b = 2 Else b = 3\n If a = 2\n ElseIf a = 3 Then\n Else\n EndIf\n Select a\n Case 1\n Default\n End Select\n For p.P = Each P\n Next\n Repeat\n Until KeyHit(1)\n While Not 0\n Wend\n Return b\nEnd Function\n.start\nGosub start\n"),
    ("kix", "; it's\nBreak On\n$x = 'a \"b\"'\n$y = \"it's $x\"\nIf $x = 1 AND $y\n  ? \"yes\"\nElse\n  GoTo done\nEndIf\nSelect\n  Case $x = 1\n  Case 1\nEndSelect\nDo $x = $x + 1 Until $x > 3\nFor Each $a In $b\nNext\nWhile $x\nLoop\nFunction Go($a, optional $b)\n  $Go = Len($a)\nEndFunction\n:done\n"),
    ("avs", "# it's\nfunction go(clip c, int \"x\") {\n  x = default(x, 1)\n  return c.Crop(0, 0, \\\n    -x, 0)\n}\n/* \" */\n[* a [* b *] *]\nAviSource(\"it's.avi\")\ngo(x=2)\nx = \"\"\"a \"b\" c\"\"\"\n"),
    ("fcST", r#"(* it's *)
TYPE
  P : STRUCT
    x : INT;
  END_STRUCT;
  E : (a, b);
END_TYPE
FUNCTION_BLOCK Motor
VAR_INPUT
  go : BOOL := FALSE; // it's
END_VAR
VAR
  t : TON;
  s : STRING := 'it$'s';
END_VAR
IF go AND NOT t.Q THEN
  t(IN := TRUE, PT := T#1s);
ELSIF go THEN
  ;
ELSE
  FOR i := 1 TO 3 DO x := i; END_FOR;
END_IF;
CASE i OF
  1: x := 1;
ELSE
  x := 2;
END_CASE;
WHILE x DO END_WHILE
REPEAT x := 1; UNTIL x END_REPEAT;
END_FUNCTION_BLOCK
PROGRAM Main
VAR m : Motor; END_VAR
m(go := TRUE);
END_PROGRAM
"#),
    ("rebol", "REBOL [Title: \"it's\"]\n; it's (\ngo: func [\"doc\" a [integer!] /local b] [\n  if a = 1 [print {a {b} \"c}]\n  foreach x [1 2] [probe x]\n  parse \"a\" [some [\"a\" | #\"b\"]]\n]\ngo 1\n"),
    ("asn1", "-- it's\nTEST-MIB DEFINITIONS ::= BEGIN\nIMPORTS enterprises, Integer32 FROM SNMPv2-SMI;\ntest OBJECT IDENTIFIER ::= { enterprises 1 }\nTestEntry ::= SEQUENCE { a Integer32, b OCTET STRING (SIZE (0..5)) }\na OBJECT-TYPE\n  SYNTAX Integer32\n  MAX-ACCESS read-only\n  STATUS current\n  DESCRIPTION \"a long\n    \"\"text\"\" {\"\n  ::= { test 1 }\nEND\n"),
    ("actionscript", "package a.b {\n  import flash.display.*;\n  // it's\n  public class X extends Sprite {\n    private var r:RegExp = /[\"'/(]+\\/\"/g;\n    private var s:String = 'it\\'s';\n    public function X(a:int = 1, ...rest) {\n      var y:Number = a / 2 / 3;\n      if (a) { trace(\"}\"); }\n    }\n    public function get z():int { return 1; }\n  }\n}\n"),
    ("hollywood", "; it's\n@DISPLAY {Title = \"x\", Width = 1}\nConst #A = 1\nFunction p_Go(a, b)\n  Local t = {a = 1, b = 2}\n  If a = 1 Then Return(1)\n  If a = 2\n  ElseIf b\n  Else\n  EndIf\n  Repeat\n  Until a\n  For Local i = 1 To 2\n  Next\n  While a\n  Wend\n  Switch a\n  Case 1:\n  Default:\n  EndSwitch\nEndFunction\nInstallEventHandler({OnMouseDown = Function(m) DebugPrint(m) EndFunction})\n"),
    ("escript", "use uo;\ninclude \"include/x\";\n// it's\nconst A := 1;\nprogram Go(who, text)\n  var a := {}, b := \"x\\\"y\";\n  if (a) return 1; endif\n  if (a and\n      b)\n  elseif (b)\n  else\n  endif\n  while (a) endwhile\n  foreach x in a\n  endforeach\n  for i := 1 to 3\n  endfor\n  case (a)\n    1: break;\n    default:\n  endcase\n  do\n  dowhile (a);\nendprogram\nfunction f(byref a, b := 1)\nendfunction\n"),
    ("nncrontab", "# it's\n0,30 8-18/2 * jan-mar mon-fri run\n*/5 * * * * \"a b\" x\n@daily y\n#( Task\nTime: 0 10 * * *\nAction:\n  MSG: \"Hi\"\n)#\n"),
    ("visualprolog", "% it's\nimplement main\n    open core\n\nclass predicates\n    go : (integer X, string* L) -> integer N determ.\nclauses\n    go(X, [H|_]) = N :- X > 1, !, N = uncheckedConvert(integer, X), stdio::write(\"a\\n\", @\"b\\\", H).\n    go(_, []) = 1.\n    run() :- if X = 1 then foo() else bar() end if, foreach member(Y, L) do stdio::write(Y) end foreach.\nend implement main\n\ngoal\n    mainExe::run(main::run).\n"),
    ("smalltalk", "\"it's a comment\"\nObject subclass: #Animal\n    instanceVariableNames: 'name'\n    classVariableNames: ''\n    package: 'Zoo'\n| a b |\na := $'. b := #(1 $\" 3).\na := [:x | x + 1] value: 2.\nTranscript showCr: 'it''s ', a printString.\n"),
    ("txt2tags", "Title\nIt's me\n%%date\n\n%!target: html\n\n= Head =[head]\n\n**bold** //it// [link #head]\n\n```\n**x\n```\n"),
    ("gui4cli", "// it's\nWINDOW 0 0 100 100 \"x\"\nxOnLoad\n  GUIWindow a\n  if $x = 1\n  endif\nxRoutine go\n  Say \"it's\"\n"),
    ("baanc", "| it's\ndeclaration:\n    table ttccom001 | x\n    extern domain tcbpid a\n    long i, j\nbefore.program:\n    if i = 1 then\n        go(1)\n    endif\nfunctions:\nfunction extern long go(long x)\n{\n    select ttccom001.* from ttccom001\n    where ttccom001._index1 = {:a}\n    selectdo\n    endselect\n    return(x)\n}\n"),
    ("oscript", "// it's\nfunction Assoc Go( Object prgCtx, List items )\n\tAssoc a = Assoc.CreateAssoc()\n\tString s = 'it''s'\n\tInteger i\n\tfor i in items\n\t\tif i == 1\n\t\t\techo( \"x\" )\n\t\telse\n\t\tend\n\tend\n\treturn a\nend\n"),
    ("diff", "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@ fn x()\n a\n-b\n+c\n d\n@@ -10 +10,2 @@\n-x\n+y\n+z\n\\ No newline at end of file\n"),
    ("diff", "1,2c1\n< a\n< b\n---\n> c\n5d3\n< x\n"),
    ("ihex", ":10010000214601360121470136007EFE09D2190140\n:00000001FF\n"),
    ("srec", "S00F000068656C6C6F202020202000003C\nS5030003F9\nS9030000FC\n"),
    ("errorlist", "main.c:3:4: error: it's \"bad\n"),
    ("escseq", "\u{1b}[1;31mred\u{1b}[0m it's (\n"),
];

#[test]
fn correct_code_has_no_problems() {
    let mut wrong = Vec::new();
    for (language, text) in CORRECT {
        for text in [text.to_string(), text.replace('\n', "\r\n")] {
            let found = Doc::one(language, &text).problems();
            if !found.is_empty() {
                wrong.push(format!("{language}: {found:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for l in languages() {
        assert!(
            l == "tehex" || l == "props" || CORRECT.iter().any(|(x, _)| *x == l),
            "no sample for {l}"
        );
    }
}

#[test]
fn mistakes_are_found() {
    let cases: &[(&str, &str, &str)] = &[
        ("autoit", "Func A()\nIf 1 Then\nEndFunc\n", "2: "),
        ("autoit", "$x = \"open\n", "1: "),
        ("autoit", "_Nope(1)\n", "1: No function is called \"_Nope\""),
        ("autoit", "Func A()\nEndFunc\nFunc a()\nEndFunc\n", "3: "),
        ("autoit", "x(1\n", "1: "),
        (
            "batch",
            "goto nope\n:nop\n",
            "1: No label is called \"nope\"",
        ),
        ("batch", "if exist x (\n)\nelse (\n)\n", "3: "),
        ("batch", ":a\n:a\n", "2: "),
        ("vb", "Sub A()\nIf x Then\nEnd Sub\n", "2: "),
        ("vb", "Sub A()\n", "1: "),
        ("vb", "x = \"open\n", "1: "),
        (
            "nsis",
            "Section a\nCall Nope\nSectionEnd\n",
            "2: No function is called \"Nope\"",
        ),
        ("nsis", "Section a\n${If} 1 == 1\nSectionEnd\n", "2: "),
        (
            "nsis",
            "!insertmacro Nope\n",
            "1: No macro is called \"Nope\"",
        ),
        (
            "inno",
            "[Setup]\nAppName=x\nAppVersion=1\n[Code]\nprocedure A;\nbegin\n",
            "6: ",
        ),
        ("tcl", "proc a {} {\n", "1: "),
        (
            "registry",
            "Windows Registry Editor Version 5.00\n[HKEY_NOPE\\x]\n",
            "2: ",
        ),
        (
            "registry",
            "Windows Registry Editor Version 5.00\n[HKEY_CURRENT_USER\\x]\n\"a\"=dword:xyz\n",
            "3: ",
        ),
        ("rc", "A DIALOG 1,2,3,4\nBEGIN\n", "2: "),
        ("sas", "%macro a;\n", "1: "),
        ("postscript", "/a { 1 def\n", "1: "),
        ("spice", "t\n.subckt a b\n", "2: "),
        ("csound", "instr 1\n", "1: "),
        ("freebasic", "Sub a()\nIf 1 Then\nEnd Sub\n", "2: "),
        ("purebasic", "Procedure a()\nIf 1\nEndProcedure\n", "2: "),
        (
            "blitzbasic",
            "Function a()\nFor i = 1 To 2\nEnd Function\n",
            "2: ",
        ),
        ("kix", "If 1\n", "1: "),
        ("fcST", "PROGRAM a\nIF x THEN\nEND_PROGRAM\n", "2: "),
        ("rebol", "a: [1 2\n", "1: "),
        ("actionscript", "class A {\n", "1: "),
        ("hollywood", "Function a()\n", "1: "),
        ("escript", "program a()\nif (1)\nendprogram\n", "2: "),
        ("nncrontab", "61 * * * * x\n", "1: "),
        ("visualprolog", "implement a\n", "1: "),
        ("smalltalk", "a := (1 + 2.\n", "1: "),
        ("diff", "--- a\n+++ b\n@@ -1,3 +1,3 @@\n a\n-b\n+c\n", "3: "),
        (
            "ihex",
            ":10010000214601360121470136007EFE09D2190141\n:00000001FF\n",
            "1: ",
        ),
        ("srec", "S9030000FD\n", "1: "),
    ];
    let mut wrong = Vec::new();
    for (language, text, expected) in cases {
        let found = Doc::one(language, text).problems();
        if !found.iter().any(|f| f.starts_with(expected)) {
            wrong.push(format!(
                "{language}: {text:?} expected {expected:?}, found {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn completion_knows_the_file_and_the_language() {
    let cases: &[(&str, &str, &[&str], &[&str])] = &[
        ("autoit", "Global $gOne\nFunc Go($param)\n Local $loc\n $‸\nEndFunc\nFunc B()\n Local $other\nEndFunc\n", &["$gOne", "$param", "$loc"], &["$other", "MsgBox"]),
        ("autoit", "Func Mine()\nEndFunc\nM‸", &["MsgBox", "Mine", "Func …"], &[]),
        ("autoit", "$x = \"M‸\"", &[], &["MsgBox"]),
        ("autoit", "; M‸", &[], &["MsgBox"]),
        ("batch", "set \"name=1\"\necho %n‸", &["%name%", "%PATH%"], &["echo"]),
        ("batch", ":there\ngoto t‸", &["there"], &[]),
        ("tcl", "proc go {} {}\nset x 1\nputs $‸", &["$x"], &["go", "puts"]),
        ("nsis", "Var dir\nSection\n SetOutPath $‸", &["$dir", "$INSTDIR"], &["SetOutPath"]),
        ("inno", "[Setup]\nComp‸", &["Compression"], &["Source:"]),
        ("inno", "[Files]\nSource: \"a\"; Flags: ignoreversion re‸", &["recursesubdirs"], &["ignoreversion", "Compression"]),
        ("inno", "[Files]\nSource: \"a\"; D‸", &["DestDir:"], &["Compression"]),
        ("inno", "[Setup]\nCompression=l‸", &["lzma"], &["AppName"]),
        ("vb", "Sub Go()\n Dim alpha\n a‸\nEnd Sub", &["alpha", "Abs"], &[]),
        ("spice", "t\n.sub‸", &[".subckt"], &["R1"]),
    ];
    let mut wrong = Vec::new();
    for (language, text, with, without) in cases {
        let labels = Doc::one(language, text).labels();
        for w in *with {
            if !labels.iter().any(|l| l == w) {
                wrong.push(format!(
                    "{language} {text:?}: no {w} in {:?}",
                    &labels[..labels.len().min(30)]
                ));
            }
        }
        for w in *without {
            if labels.iter().any(|l| l == w) {
                wrong.push(format!("{language} {text:?}: {w} does not belong there"));
            }
        }
    }
    let mut d = Doc::new(
        "props",
        &[(".editorconfig", "root = true\n[*]\nindent_style = ‸\n")],
    );
    if d.labels() != ["space", "tab"] {
        wrong.push(format!("editorconfig: {:?}", d.labels()));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_snippet_keeps_dollars_and_its_own_indentation() {
    let mut d = Doc::one("autoit", "\tFo‸");
    let v = d.ask("completion", json!({}));
    let item = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["label"] == "For …")
        .unwrap();
    let (text, at) = crate::manager::expand_snippet(item["textEdit"]["newText"].as_str().unwrap());
    // (that of the line is added by who puts it in)
    assert_eq!(text, "For $i = 1 To 10\n\t\nNext");
    assert_eq!(at, Some(9));
    assert_eq!(item["documentation"], "For $i = 1 To 10\n\t\nNext");
}

#[test]
fn hover_shows_the_documentation() {
    let cases = [
        ("autoit", "Msg‸Box(0, 1, 2)", "MsgBox(flag, \"title\""),
        (
            "autoit",
            "; Adds two numbers.\nFunc Add($a, $b)\nEndFunc\nAd‸d(1, 2)",
            "Adds two numbers.",
        ),
        ("batch", "set‸local", "Keeps changes"),
        ("batch", "echo %PA‸TH%", "folders programs"),
        ("nsis", "${I‸f} 1 == 1\n${EndIf}", "LogicLib"),
        ("nsis", "SetOutPath $INST‸DIR", "installed to"),
        (
            "inno",
            "[Files]\nSource: \"a\"; Fla‸gs: 32bit",
            "How the file is installed",
        ),
        ("tcl", "lappe‸nd x 1", "Adds elements"),
        ("nncrontab", "0 ‸9 * * 1-5 x", "At 09:00"),
        ("spice", "t\nR1 a b 4.‸7k", ""),
    ];
    let mut wrong = Vec::new();
    for (language, text, expected) in cases {
        let h = Doc::one(language, text).hover();
        if !h.contains(expected) {
            wrong.push(format!("{language} {text:?}: {h:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn definitions_are_found_in_included_files() {
    let mut d = Doc::new(
        "autoit",
        &[
            (
                "lib/util.au3",
                "Global Const $LIMIT = 5\nFunc _Util($x)\nEndFunc\n",
            ),
            ("main.au3", "#include \"lib\\util.au3\"\n_Ut‸il($LIMIT)\n"),
        ],
    );
    assert_eq!(d.definition(), "lib/util.au3:2:5");
    assert_eq!(d.problems(), Vec::<String>::new());
    assert!(d.hover().contains("util.au3, line 2"), "{}", d.hover());
    d.at = (0, 12);
    assert_eq!(d.definition(), "lib/util.au3:1:0");
    assert_eq!(
        d.ask("documentLink", json!({})).as_array().unwrap().len(),
        1
    );

    let mut d = Doc::one("batch", "call :su‸b\nexit /b\n:sub\n");
    assert_eq!(d.definition(), "test.x:3:1");
    let mut d = Doc::one("autoit", "Func A($x)\n Return $‸x\nEndFunc\n$x = 1\n");
    assert_eq!(d.definition(), "test.x:1:7");
}

#[test]
fn an_error_leads_to_its_line() {
    let mut d = Doc::new(
        "errorlist",
        &[
            ("src/a.c", "x\ny\nz\n"),
            ("out.err", "src/a.c:2:1: er‸ror: x\n"),
        ],
    );
    assert_eq!(d.definition(), "src/a.c:2:0");
}

#[test]
fn renaming_stays_in_its_scope() {
    let text = "Func A($x)\n Return $x ; $x\nEndFunc\n$x‸ = 1\nMsgBox(0, \"$x\", $X)\n";
    let mut d = Doc::one("autoit", text);
    let v = d.ask("rename", json!({"newName": "$new"}));
    let edits = v["changes"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let mut lines: Vec<u64> = edits
        .iter()
        .map(|e| e["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    lines.sort();
    assert_eq!(lines, [3, 4]);
    assert!(edits.iter().all(|e| e["newText"] == "$new"));

    let mut d = Doc::one("batch", "goto e‸nd\necho end\n:end\n");
    let v = d.ask("rename", json!({"newName": "done"}));
    assert_eq!(
        v["changes"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn parameters_are_shown_while_a_call_is_typed() {
    let mut d = Doc::one("autoit", "Func Add($a, $b)\nEndFunc\nAdd(1, ‸");
    let v = d.ask("signatureHelp", json!({}));
    assert_eq!(v["signatures"][0]["label"], "Add($a, $b)");
    assert_eq!(v["activeParameter"], 1);
    let mut d = Doc::one("vb", "x = Left(Mid(a, 1), ‸");
    let v = d.ask("signatureHelp", json!({}));
    assert_eq!(v["signatures"][0]["label"], "Left(string, length)");
    assert_eq!(v["activeParameter"], 1);
}

#[test]
fn a_wrong_checksum_is_corrected() {
    let mut d = Doc::one(
        "ihex",
        ":10010000214601360121470136007EFE09D2190141\n:00000001FE\n",
    );
    let here = json!({"line": 0, "character": 42});
    let v = d.ask(
        "codeAction",
        json!({"range": {"start": here, "end": here}, "context": {"diagnostics": []}}),
    );
    let v = v.as_array().unwrap();
    assert_eq!(v.len(), 2, "{v:?}");
    let edit = v[0]["edit"]["changes"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(edit[0]["newText"], "40");
}

#[test]
fn the_outline_nests() {
    let cases = [
        (
            "vb",
            "Class A\nSub B()\nDim x\nEnd Sub\nEnd Class\nSub C()\nEnd Sub",
            "A(B) C",
        ),
        (
            "nsis",
            "SectionGroup g\nSection \"a b\"\nSectionEnd\nSectionGroupEnd\nFunction f\nFunctionEnd",
            "g(a b) f",
        ),
        (
            "inno",
            "[Setup]\nAppName=x\n[Code]\nprocedure P;\nbegin\nend;",
            "Setup Code(P)",
        ),
        ("ini", "[a]\nx=1\n[b]\ny=2", "a(x) b(y)"),
        (
            "tcl",
            "namespace eval n {\nproc p {} {\nset x 1\n}\n}",
            "n(p)",
        ),
        ("batch", ":a\necho\n:b", "a b"),
    ];
    let mut wrong = Vec::new();
    for (language, text, expected) in cases {
        let o = Doc::one(language, text).outline();
        if o != expected {
            wrong.push(format!("{language}: {o}, expected {expected}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A file of 20,000 lines is read fast enough to do so while typing.
#[test]
fn a_large_file_is_read_quickly() {
    let one = "Func F%()\n\tLocal $a = \"x\", $b\n\tIf $a Then\n\t\tMsgBox(0, $a, $b) ; note\n\tEndIf\nEndFunc\n";
    let text: String = (0..3400)
        .map(|i| one.replace('%', &i.to_string()))
        .collect();
    let start = std::time::Instant::now();
    let mut d = Doc::one("autoit", &text);
    assert_eq!(d.problems(), Vec::<String>::new());
    let took = start.elapsed();
    // without optimization, on a busy machine
    assert!(took < std::time::Duration::from_secs(20), "{took:?}");
    eprintln!("20,400 lines in {took:?}");
}

/// Typing `$` or `=` opens the list only where the language has names for it.
#[test]
fn marks_open_the_list_where_they_begin_a_name() {
    let cases = [
        ("autoit", "$x = 1\n$‸", "$", true),
        ("batch", "set a=1\necho %‸", "%", true),
        ("batch", "set a=1\necho %a%‸", "%", false),
        ("batch", "@‸", "@", false),
        ("inno", "[Setup]\nCompression=‸", "=", true),
        ("inno", "[Setup]\nAppName=‸", "=", false),
        ("vb", "x =‸", "=", false),
        ("nsis", "${‸", "{", true),
        ("vb", "x = \"$‸", "$", false),
    ];
    for (language, text, typed, opens) in cases {
        let mut d = Doc::one(language, text);
        let v = d.ask(
            "completion",
            json!({"context": {"triggerKind": 2, "triggerCharacter": typed}}),
        );
        let any = v["items"].as_array().is_some_and(|i| !i.is_empty());
        assert_eq!(any, opens, "{language} {text:?}");
    }
}

/// Code that is being typed is cut off anywhere.
#[test]
fn unfinished_code_is_survived() {
    for (language, text) in CORRECT {
        let text = text.replace('e', "é").replace("éx", "ex");
        for text in [
            text,
            CORRECT
                .iter()
                .find(|(l, _)| l == language)
                .unwrap()
                .1
                .to_string(),
        ] {
            let step = text.len() / 12 + 1;
            for n in (0..text.len()).step_by(step) {
                let end = text.floor_char_boundary(n);
                let mut d = Doc::one(language, &format!("{}‸", &text[..end]));
                d.problems();
                d.labels();
                d.hover();
                d.definition();
                d.ask("signatureHelp", json!({}));
                d.outline();
            }
        }
    }
}
