//! How each language folds: the syntax of its comments and strings, and
//! the folder that finds its blocks (see [`crate::fold_scan`]).
//!
//! - braces for the C family, brackets too for JSON, parentheses for Lisp;
//! - begin/end keywords for Pascal, Ruby, Lua, SQL, Ada, VHDL, Verilog,
//!   MATLAB, Erlang, OCaml, shells, CMake, NSIS, assembler, TeX, SAS, ...;
//! - statements for the BASIC family (VB, VBScript, AutoIt, PureBasic,
//!   FreeBasic, BlitzBasic, KiXtart, Hollywood) and Fortran;
//! - sections for INI files, TOML, the registry, Inno Setup, COBOL and
//!   diffs.

use crate::fold_scan::{self as scan, Cx, DocBlocks, Folder, Hash, Heredoc, Prev, Syntax, Tick};
use nex_core::LangType;

// ----- syntaxes ---------------------------------------------------------------

pub const C: Syntax = Syntax {
    line: &["//"],
    block: &[("/*", "*/")],
    quotes: "\"",
    tick: Tick::CharIfClosed,
    preprocessor: true,
    raw: &[("R\"(", ")\"")],
    ..scan::PLAIN
};
pub const CS: Syntax = Syntax {
    raw: &[("\"\"\"", "\"\"\""), ("@\"", "\"")],
    ..C
};
pub const JAVA: Syntax = Syntax {
    preprocessor: false,
    raw: &[("\"\"\"", "\"\"\"")],
    ..C
};
pub const JS: Syntax = Syntax {
    preprocessor: false,
    quotes: "\"'",
    tick: Tick::Quote,
    raw: &[("`", "`")],
    ..C
};
pub const GO: Syntax = Syntax {
    raw: &[("`", "`")],
    ..JAVA
};
pub const RUST: Syntax = Syntax {
    nested: true,
    raw: &[
        ("r###\"", "\"###"),
        ("r##\"", "\"##"),
        ("r#\"", "\"#"),
        ("br\"", "\""),
        ("r\"", "\""),
    ],
    ml_quotes: "\"",
    quotes: "",
    ..JAVA
};
pub const SWIFT: Syntax = Syntax {
    nested: true,
    raw: &[("\"\"\"", "\"\"\"")],
    ..C
};
pub const D: Syntax = Syntax {
    block: &[("/*", "*/"), ("/+", "+/")],
    raw: &[("`", "`"), ("r\"", "\"")],
    ..JAVA
};
pub const CSS: Syntax = Syntax {
    line: &[],
    quotes: "\"'",
    tick: Tick::Quote,
    ..JAVA
};
pub const JSON: Syntax = Syntax {
    quotes: "\"'",
    tick: Tick::Quote,
    ..JAVA
};
pub const PHP: Syntax = Syntax {
    line: &["//", "#"],
    quotes: "",
    ml_quotes: "\"'`",
    tick: Tick::Quote,
    heredoc: Heredoc::Php,
    raw: &[],
    ..JAVA
};
pub const HASH: Syntax = Syntax {
    line: &["#"],
    quotes: "\"'",
    ..scan::PLAIN
};
pub const PERL: Syntax = Syntax {
    ml_quotes: "\"'`",
    quotes: "",
    hash: Hash::NotAfterDollar,
    heredoc: Heredoc::Upper,
    doc_blocks: DocBlocks::Pod,
    ..HASH
};
pub const RAKU: Syntax = Syntax {
    doc_blocks: DocBlocks::Pod,
    ..HASH
};
pub const POWERSHELL: Syntax = Syntax {
    block: &[("<#", "#>")],
    raw: &[("@\"", "\"@"), ("@'", "'@")],
    ..HASH
};
pub const R: Syntax = HASH;
pub const TCL: Syntax = Syntax {
    quotes: "\"",
    hash: Hash::WordStart,
    ..HASH
};
pub const SHELL: Syntax = Syntax {
    quotes: "",
    ml_quotes: "\"'`",
    hash: Hash::WordStart,
    heredoc: Heredoc::Shell,
    raw: &[("${", "}")],
    ..HASH
};
pub const PYTHON: Syntax = Syntax {
    raw: &[("\"\"\"", "\"\"\""), ("'''", "'''")],
    fold_raw: true,
    ..HASH
};
pub const COFFEE: Syntax = Syntax {
    block: &[("###", "###")],
    raw: &[("\"\"\"", "\"\"\""), ("'''", "'''")],
    ..HASH
};
pub const NIM: Syntax = Syntax {
    block: &[("#[", "]#")],
    nested: true,
    raw: &[("\"\"\"", "\"\"\"")],
    ..HASH
};
pub const HASKELL: Syntax = Syntax {
    line: &["--"],
    block: &[("{-", "-}")],
    nested: true,
    quotes: "\"",
    ..scan::PLAIN
};
pub const LUA: Syntax = Syntax {
    line: &["--"],
    block: &[("--[==[", "]==]"), ("--[=[", "]=]"), ("--[[", "]]")],
    raw: &[("[==[", "]==]"), ("[=[", "]=]"), ("[[", "]]")],
    quotes: "\"'",
    ..scan::PLAIN
};
pub const RUBY: Syntax = Syntax {
    ml_quotes: "\"'`",
    quotes: "",
    heredoc: Heredoc::Upper,
    doc_blocks: DocBlocks::Ruby,
    ..HASH
};
pub const PASCAL: Syntax = Syntax {
    line: &["//"],
    block: &[("{", "}"), ("(*", "*)")],
    quotes: "'",
    doubled: true,
    ci: true,
    pascal_directives: true,
    ..scan::PLAIN
};
pub const SQL: Syntax = Syntax {
    line: &["--"],
    block: &[("/*", "*/")],
    ml_quotes: "'",
    quotes: "\"",
    raw: &[("`", "`")],
    doubled: true,
    ci: true,
    ..scan::PLAIN
};
pub const MSSQL: Syntax = Syntax {
    raw: &[("[", "]")],
    ..SQL
};
pub const ADA: Syntax = Syntax {
    line: &["--"],
    quotes: "\"",
    doubled: true,
    tick: Tick::CharIfClosed,
    ci: true,
    ..scan::PLAIN
};
pub const VHDL: Syntax = Syntax {
    block: &[("/*", "*/")],
    ..ADA
};
pub const VERILOG: Syntax = Syntax {
    preprocessor: false,
    word_extra: "`$",
    tick: Tick::Quote,
    raw: &[],
    ..C
};
pub const MATLAB: Syntax = Syntax {
    line: &["%", "#"],
    block: &[("%{", "%}"), ("#{", "#}")],
    quotes: "\"",
    tick: Tick::Transpose,
    ..scan::PLAIN
};
pub const ERLANG: Syntax = Syntax {
    line: &["%"],
    quotes: "\"'",
    dollar_char: true,
    ..scan::PLAIN
};
pub const CAML: Syntax = Syntax {
    block: &[("(*", "*)")],
    nested: true,
    quotes: "\"",
    tick: Tick::CharIfClosed,
    ..scan::PLAIN
};
pub const CMAKE: Syntax = Syntax {
    block: &[("#[[", "]]")],
    ml_quotes: "\"",
    quotes: "",
    raw: &[("[[", "]]")],
    ci: true,
    ..HASH
};
pub const MAKEFILE: Syntax = Syntax { quotes: "", ..HASH };
pub const BATCH: Syntax = Syntax {
    line: &["::"],
    quotes: "\"",
    ci: true,
    ..scan::PLAIN
};
pub const NSIS: Syntax = Syntax {
    line: &[";", "#"],
    block: &[("/*", "*/")],
    quotes: "\"'`",
    ci: true,
    word_extra: "!${}.",
    ..scan::PLAIN
};
pub const INNO_CODE: Syntax = PASCAL;
pub const ASM: Syntax = Syntax {
    line: &[";"],
    quotes: "\"'",
    ci: true,
    word_extra: ".%@?$",
    ..scan::PLAIN
};
pub const TEX: Syntax = Syntax {
    line: &["%"],
    tex: true,
    ..scan::PLAIN
};
pub const LISP: Syntax = Syntax {
    line: &[";"],
    block: &[("#|", "|#")],
    nested: true,
    ml_quotes: "\"",
    raw: &[("#\\", " ")],
    ..scan::PLAIN
};
pub const SMALLTALK: Syntax = Syntax {
    block: &[("\"", "\"")],
    ml_quotes: "'",
    doubled: true,
    ..scan::PLAIN
};
pub const FORTH: Syntax = Syntax {
    line: &["\\ "],
    block: &[("( ", ")")],
    quotes: "\"",
    ..scan::PLAIN
};
pub const REBOL: Syntax = Syntax {
    line: &[";"],
    quotes: "\"",
    raw: &[("{", "}")],
    ..scan::PLAIN
};
pub const AVS: Syntax = Syntax {
    line: &["#"],
    block: &[("/*", "*/"), ("[*", "*]")],
    quotes: "\"",
    raw: &[("\"\"\"", "\"\"\"")],
    ..scan::PLAIN
};
pub const SEMI: Syntax = Syntax {
    line: &[";"],
    quotes: "\"",
    ci: true,
    ..scan::PLAIN
};
pub const CSOUND: Syntax = Syntax {
    line: &[";", "//"],
    block: &[("/*", "*/")],
    quotes: "\"",
    ..scan::PLAIN
};
pub const SAS: Syntax = Syntax {
    line: &[],
    block: &[("/*", "*/")],
    quotes: "\"'",
    ci: true,
    word_extra: "%",
    ..scan::PLAIN
};
pub const SPICE: Syntax = Syntax {
    line: &[";"],
    ci: true,
    word_extra: ".",
    fixed_form: false,
    ..scan::PLAIN
};
pub const PROLOG: Syntax = Syntax {
    line: &["%"],
    block: &[("/*", "*/")],
    quotes: "\"'",
    ..scan::PLAIN
};
pub const ASN1: Syntax = Syntax {
    line: &["--"],
    block: &[("/*", "*/")],
    quotes: "\"",
    ..scan::PLAIN
};
pub const VB: Syntax = Syntax {
    line: &["'"],
    quotes: "\"",
    doubled: true,
    ci: true,
    word_extra: "#",
    ..scan::PLAIN
};
pub const AUTOIT: Syntax = Syntax {
    line: &[";"],
    quotes: "\"'",
    doubled: true,
    ci: true,
    word_extra: "#-$@",
    ..scan::PLAIN
};
pub const PUREBASIC: Syntax = Syntax {
    line: &[";"],
    quotes: "\"",
    tick: Tick::CharIfClosed,
    ci: true,
    word_extra: "#$",
    ..scan::PLAIN
};
pub const FREEBASIC: Syntax = Syntax {
    line: &["'"],
    block: &[("/'", "'/")],
    quotes: "\"",
    ci: true,
    word_extra: "#",
    ..scan::PLAIN
};
pub const SEMI_BASIC: Syntax = Syntax {
    line: &[";"],
    block: &[("/*", "*/")],
    quotes: "\"",
    ci: true,
    word_extra: "#$@",
    ..scan::PLAIN
};
pub const FORTRAN: Syntax = Syntax {
    line: &["!"],
    quotes: "\"'",
    doubled: true,
    ci: true,
    ..scan::PLAIN
};
pub const FORTRAN_FIXED: Syntax = Syntax {
    fixed_form: true,
    ..FORTRAN
};
pub const TOML: Syntax = Syntax {
    raw: &[("\"\"\"", "\"\"\""), ("'''", "'''")],
    ..HASH
};
pub const YAML: Syntax = HASH;

// ----- how a language folds -------------------------------------------------

/// How a language folds.
pub enum Method {
    /// Opening and closing characters.
    Chars(Syntax, &'static str, &'static str),
    /// Keywords (and characters).
    Keywords(Syntax, &'static Kw),
    /// BASIC statements.
    Basic(Syntax, Flavor),
    Fortran(Syntax),
    /// Indentation, with what the syntax folds laid over it.
    Indent(Option<Syntax>),
    /// Tags, with braces in scripts and styles.
    Tags,
    Sections(Sections),
    Makefile(Syntax),
    Toml(Syntax),
    Inno(Syntax),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sections {
    Ini,
    Registry,
    Diff,
    Cobol,
}

pub fn method(t: LangType) -> Method {
    use LangType as L;
    use Method::*;
    match t {
        L::XML | L::HTML | L::ASP | L::JSP | L::PHP => Tags,
        L::C | L::CPP | L::OBJC => Chars(C, "{", "}"),
        L::RC => Keywords(C, &RC_KW),
        L::CS => Chars(CS, "{", "}"),
        L::JAVA | L::FLASH | L::BAANC | L::GUI4CLI => Chars(JAVA, "{", "}"),
        L::JAVASCRIPT | L::JS_EMBEDDED | L::TYPESCRIPT => Chars(JS, "{", "}"),
        L::GOLANG => Chars(GO, "{", "}"),
        L::RUST => Chars(RUST, "{", "}"),
        L::SWIFT => Chars(SWIFT, "{", "}"),
        L::D => Chars(D, "{", "}"),
        L::CSS => Chars(CSS, "{", "}"),
        L::JSON | L::JSON5 => Chars(JSON, "{[", "}]"),
        L::PERL => Chars(PERL, "{", "}"),
        L::RAKU => Chars(RAKU, "{", "}"),
        L::POWERSHELL => Chars(POWERSHELL, "{", "}"),
        L::R => Chars(R, "{", "}"),
        L::TCL => Chars(TCL, "{", "}"),
        L::AVS => Chars(AVS, "{", "}"),
        L::LISP | L::SCHEME => Chars(LISP, "(", ")"),
        L::SMALLTALK => Chars(SMALLTALK, "[", "]"),
        L::REBOL => Chars(REBOL, "[(", "])"),
        L::PASCAL => Keywords(PASCAL, &PASCAL_KW),
        L::RUBY => Keywords(RUBY, &RUBY_KW),
        L::LUA => Keywords(LUA, &LUA_KW),
        L::SQL => Keywords(SQL, &SQL_KW),
        L::MSSQL => Keywords(MSSQL, &SQL_KW),
        L::ADA => Keywords(ADA, &ADA_KW),
        L::VHDL => Keywords(VHDL, &VHDL_KW),
        L::VERILOG => Keywords(VERILOG, &VERILOG_KW),
        L::MATLAB => Keywords(MATLAB, &MATLAB_KW),
        L::ERLANG => Keywords(ERLANG, &ERLANG_KW),
        L::CAML => Keywords(CAML, &CAML_KW),
        L::BASH => Keywords(SHELL, &SHELL_KW),
        L::CMAKE => Keywords(CMAKE, &CMAKE_KW),
        L::BATCH => Keywords(BATCH, &BATCH_KW),
        L::NSIS => Keywords(NSIS, &NSIS_KW),
        L::ASM => Keywords(ASM, &ASM_KW),
        L::TEX | L::LATEX => Keywords(TEX, &TEX_KW),
        L::FORTH => Keywords(FORTH, &FORTH_KW),
        L::ESCRIPT => Keywords(JAVA, &ESCRIPT_KW),
        L::OSCRIPT => Keywords(Syntax { ci: true, ..JAVA }, &OSCRIPT_KW),
        L::CSOUND => Keywords(CSOUND, &CSOUND_KW),
        L::SAS => Keywords(SAS, &SAS_KW),
        L::SPICE => Keywords(SPICE, &SPICE_KW),
        L::VISUALPROLOG => Keywords(PROLOG, &PROLOG_KW),
        L::ASN1 => Keywords(ASN1, &ASN1_KW),
        L::VB => Basic(VB, Flavor::Vb),
        L::AU3 => Basic(AUTOIT, Flavor::AutoIt),
        L::PUREBASIC => Basic(PUREBASIC, Flavor::Other),
        L::FREEBASIC => Basic(FREEBASIC, Flavor::Other),
        L::BLITZBASIC => Basic(SEMI, Flavor::Other),
        L::KIX => Basic(
            Syntax {
                word_extra: "$@",
                ..SEMI
            },
            Flavor::Other,
        ),
        L::HOLLYWOOD => Basic(SEMI_BASIC, Flavor::Other),
        L::FORTRAN => Fortran(FORTRAN),
        L::FORTRAN_77 => Fortran(FORTRAN_FIXED),
        L::PYTHON | L::GDSCRIPT => Indent(Some(PYTHON)),
        L::COFFEESCRIPT => Indent(Some(COFFEE)),
        L::NIM => Indent(Some(NIM)),
        L::HASKELL => Indent(Some(HASKELL)),
        L::YAML => Indent(Some(YAML)),
        L::TEXT => Indent(None),
        L::MAKEFILE => Makefile(MAKEFILE),
        L::INI | L::PROPS => Method::Sections(self::Sections::Ini),
        L::REGISTRY => Method::Sections(self::Sections::Registry),
        L::DIFF => Method::Sections(self::Sections::Diff),
        L::COBOL => Method::Sections(self::Sections::Cobol),
        L::TOML => Toml(TOML),
        L::INNO => Inno(INNO_CODE),
        _ => Chars(C, "{", "}"),
    }
}

/// Pascal's keywords, for the [Code] of Inno Setup scripts.
pub fn pascal_keywords() -> &'static Kw {
    &PASCAL_KW
}

// ----- characters -------------------------------------------------------------

pub struct Chars {
    pub open: &'static str,
    pub close: &'static str,
}

impl Folder for Chars {
    fn punct(&mut self, cx: &mut Cx, c: char) {
        if self.open.contains(c) {
            cx.open();
        } else if self.close.contains(c) {
            cx.close();
        }
    }
}

// ----- keywords ---------------------------------------------------------------

/// Where a keyword counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pos {
    Anywhere,
    /// First on its line.
    LineStart,
    /// Where a shell command can start.
    Command,
    /// Where a statement starts: first on its line or after a `;`.
    Statement,
    /// Before a `(` (CMake commands).
    Call,
}

/// Quirks of a language's keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quirk {
    None,
    Pascal,
    Ruby,
    Lua,
    Sql,
    Ada,
    Vhdl,
    Verilog,
    Matlab,
    Erlang,
    Shell,
    Sas,
    Tex,
}

pub struct Kw {
    pub open: &'static [&'static str],
    pub close: &'static [&'static str],
    /// Words a closer takes with it (`end if`, `end loop`).
    pub after_close: &'static [&'static str],
    /// Characters that open and close.
    pub chars: (&'static str, &'static str),
    pub pos: Pos,
    pub quirk: Quirk,
}

const fn kw(open: &'static [&'static str], close: &'static [&'static str]) -> Kw {
    Kw {
        open,
        close,
        after_close: &[],
        chars: ("", ""),
        pos: Pos::Anywhere,
        quirk: Quirk::None,
    }
}

static RC_KW: Kw = Kw {
    chars: ("{", "}"),
    ..kw(&["BEGIN"], &["END"])
};
static PASCAL_KW: Kw = Kw {
    quirk: Quirk::Pascal,
    ..kw(
        &[
            "begin",
            "case",
            "record",
            "try",
            "asm",
            "repeat",
            "class",
            "object",
            "interface",
        ],
        &["end", "until"],
    )
};
static RUBY_KW: Kw = Kw {
    chars: ("{[", "}]"),
    quirk: Quirk::Ruby,
    ..kw(
        &[
            "class", "module", "def", "begin", "case", "do", "if", "unless", "while", "until",
            "for",
        ],
        &["end"],
    )
};
static LUA_KW: Kw = Kw {
    chars: ("{", "}"),
    quirk: Quirk::Lua,
    ..kw(&["if", "do", "function", "repeat"], &["end", "until"])
};
static SQL_KW: Kw = Kw {
    after_close: &["if", "loop", "case", "while", "repeat", "try", "catch"],
    chars: ("(", ")"),
    quirk: Quirk::Sql,
    ..kw(&["case", "loop", "repeat"], &["end"])
};
static ADA_KW: Kw = Kw {
    after_close: &["if", "loop", "case", "record", "select", "return"],
    quirk: Quirk::Ada,
    ..kw(
        &["declare", "loop", "if", "case", "record", "select", "do"],
        &["end"],
    )
};
static VHDL_KW: Kw = Kw {
    after_close: &[
        "entity",
        "architecture",
        "package",
        "process",
        "block",
        "component",
        "if",
        "case",
        "loop",
        "record",
        "generate",
        "function",
        "procedure",
        "configuration",
        "units",
        "protected",
        "postponed",
        "context",
    ],
    quirk: Quirk::Vhdl,
    ..kw(&["loop", "record", "units", "protected"], &["end"])
};
static VERILOG_KW: Kw = Kw {
    quirk: Quirk::Verilog,
    ..kw(
        &[
            "begin",
            "case",
            "casex",
            "casez",
            "randcase",
            "fork",
            "module",
            "macromodule",
            "function",
            "task",
            "generate",
            "specify",
            "primitive",
            "table",
            "class",
            "interface",
            "package",
            "program",
            "covergroup",
            "property",
            "sequence",
            "clocking",
            "config",
            "checker",
            "`ifdef",
            "`ifndef",
        ],
        &[
            "end",
            "endcase",
            "join",
            "join_any",
            "join_none",
            "endmodule",
            "endfunction",
            "endtask",
            "endgenerate",
            "endspecify",
            "endprimitive",
            "endtable",
            "endclass",
            "endinterface",
            "endpackage",
            "endprogram",
            "endgroup",
            "endproperty",
            "endsequence",
            "endclocking",
            "endconfig",
            "endchecker",
            "`endif",
        ],
    )
};
static MATLAB_KW: Kw = Kw {
    quirk: Quirk::Matlab,
    ..kw(
        &[
            "function",
            "if",
            "for",
            "parfor",
            "while",
            "switch",
            "try",
            "classdef",
            "properties",
            "methods",
            "events",
            "enumeration",
            "spmd",
            "unwind_protect",
            "do",
        ],
        &[
            "end",
            "endfunction",
            "endif",
            "endfor",
            "endparfor",
            "endwhile",
            "endswitch",
            "end_try_catch",
            "endclassdef",
            "endproperties",
            "endmethods",
            "endevents",
            "endenumeration",
            "end_unwind_protect",
            "endspmd",
            "until",
        ],
    )
};
static ERLANG_KW: Kw = Kw {
    quirk: Quirk::Erlang,
    ..kw(
        &[
            "case", "if", "receive", "begin", "try", "maybe", "fun", "ifdef", "ifndef",
        ],
        &["end", "endif"],
    )
};
static CAML_KW: Kw = kw(&["begin", "struct", "sig", "object"], &["end"]);
static SHELL_KW: Kw = Kw {
    chars: ("{", "}"),
    pos: Pos::Command,
    quirk: Quirk::Shell,
    ..kw(&["if", "case", "do"], &["fi", "esac", "done"])
};
static CMAKE_KW: Kw = Kw {
    pos: Pos::Call,
    ..kw(
        &["if", "foreach", "while", "function", "macro", "block"],
        &[
            "endif",
            "endforeach",
            "endwhile",
            "endfunction",
            "endmacro",
            "endblock",
        ],
    )
};
static BATCH_KW: Kw = Kw {
    chars: ("(", ")"),
    ..kw(&[], &[])
};
static NSIS_KW: Kw = Kw {
    pos: Pos::LineStart,
    ..kw(
        &[
            "section",
            "sectiongroup",
            "function",
            "pageex",
            "!if",
            "!ifdef",
            "!ifndef",
            "!ifmacrodef",
            "!ifmacrondef",
            "!macro",
            "${if}",
            "${ifnot}",
            "${unless}",
            "${do}",
            "${dowhile}",
            "${dountil}",
            "${for}",
            "${foreach}",
            "${while}",
            "${select}",
            "${switch}",
        ],
        &[
            "sectionend",
            "sectiongroupend",
            "functionend",
            "pageexend",
            "!endif",
            "!macroend",
            "${endif}",
            "${endunless}",
            "${loop}",
            "${loopwhile}",
            "${loopuntil}",
            "${next}",
            "${endwhile}",
            "${endselect}",
            "${endswitch}",
        ],
    )
};
static ASM_KW: Kw = kw(
    &[
        "proc", "macro", "struct", "struc", "union", "segment", ".if", ".while", ".repeat",
        "%macro", "%if", "%ifdef", "%ifndef", "%rep", "if", "ifdef", "ifndef", "rept", "irp",
        "irpc",
    ],
    &[
        "endp",
        "endm",
        "ends",
        ".endif",
        ".endw",
        ".until",
        ".untilcxz",
        "%endmacro",
        "%endif",
        "%endrep",
        "endif",
    ],
);
static TEX_KW: Kw = Kw {
    quirk: Quirk::Tex,
    ..kw(&["\\begin", "\\begingroup"], &["\\end", "\\endgroup"])
};
static FORTH_KW: Kw = Kw {
    chars: (":", ";"),
    ..kw(&[], &[])
};
static ESCRIPT_KW: Kw = kw(
    &[
        "if", "while", "for", "foreach", "function", "program", "case", "repeat", "do",
    ],
    &[
        "endif",
        "endwhile",
        "endfor",
        "endforeach",
        "endfunction",
        "endprogram",
        "endcase",
        "until",
        "dowhile",
    ],
);
static OSCRIPT_KW: Kw = Kw {
    pos: Pos::Statement,
    ..kw(
        &["function", "if", "for", "while", "switch", "repeat"],
        &["end", "until"],
    )
};
static CSOUND_KW: Kw = kw(&["instr", "opcode"], &["endin", "endop"]);
static SAS_KW: Kw = Kw {
    pos: Pos::Statement,
    quirk: Quirk::Sas,
    ..kw(
        &["data", "proc", "do", "select", "%macro", "%do"],
        &["run", "quit", "end", "%mend", "%end"],
    )
};
static SPICE_KW: Kw = kw(&[".subckt", ".control"], &[".ends", ".endc"]);
static PROLOG_KW: Kw = Kw {
    after_close: &["class", "implement", "interface", "if", "foreach", "try"],
    ..kw(
        &["class", "implement", "interface", "if", "foreach", "try"],
        &["end"],
    )
};
static ASN1_KW: Kw = Kw {
    chars: ("{", "}"),
    ..kw(&["BEGIN"], &["END"])
};

/// A keyword that waits for what comes after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    None,
    /// Pascal's `= class`: not `= class;` nor `= class of`.
    Class {
        line: usize,
        parens: i32,
    },
    /// SQL's `begin`: not `begin transaction`.
    Begin(usize),
    /// SQL's `if ... then`.
    If(usize),
    /// SQL's `while ... do`.
    While(usize),
    /// Ada's and VHDL's `is` after a unit: not `is new`, `is separate`.
    Is(usize),
}

pub struct Keywords {
    k: &'static Kw,
    /// What is open: the keyword, and for Ada and VHDL whether its
    /// `begin` has come.
    stack: Vec<(&'static str, bool)>,
    /// The last token closed a fold.
    after_close: bool,
    pending: Pending,
    /// Parentheses (and brackets) the current token is in.
    parens: i32,
    /// Ruby: the line of a `while`/`until`/`for`, whose `do` opens nothing.
    loop_line: Option<usize>,
    /// Ruby: tokens since a `def` on its line.
    since_def: Option<u32>,
    /// Ada and VHDL: the unit (`procedure`, `entity`, ...) whose `is` comes.
    unit: bool,
    /// VHDL: an `if` or `case` whose `then`, `is` or `generate` comes.
    cond: bool,
    /// Verilog: an `extern`, `pure`, `import` or `typedef` in the statement.
    no_body: bool,
    /// SAS: a `then` or `else` came before.
    after_then: bool,
}

impl Keywords {
    pub fn new(k: &'static Kw) -> Self {
        Keywords {
            k,
            stack: Vec::new(),
            after_close: false,
            pending: Pending::None,
            parens: 0,
            loop_line: None,
            since_def: None,
            unit: false,
            cond: false,
            no_body: false,
            after_then: false,
        }
    }

    fn open(&mut self, cx: &mut Cx, w: &'static str) {
        self.open_at(cx, cx.line, w, true);
    }

    fn open_at(&mut self, cx: &mut Cx, line: usize, w: &'static str, begun: bool) {
        cx.open_at(line);
        self.stack.push((w, begun));
    }

    fn close(&mut self, cx: &mut Cx) {
        cx.close();
        self.stack.pop();
        self.after_close = true;
    }

    fn top(&self) -> Option<&'static str> {
        self.stack.last().map(|s| s.0)
    }

    fn at_pos(&self, cx: &Cx) -> bool {
        match self.k.pos {
            Pos::Anywhere => true,
            Pos::LineStart => cx.first(),
            Pos::Command => {
                cx.first()
                    || matches!(
                        cx.prev,
                        Prev::Punct(';' | '|' | '&' | '(' | '{' | ')' | '!')
                    )
                    || cx.after_word(&["then", "do", "else", "elif", "time", "in"])
            }
            Pos::Statement => {
                cx.first() || cx.after(';') || (self.k.quirk == Quirk::Sas && self.after_then)
            }
            Pos::Call => cx.next == Some('('),
        }
    }

    /// Settles a waiting keyword before `w` (a word, or None for anything
    /// else); true when `w` is used up.
    fn settle(&mut self, cx: &mut Cx, w: Option<&str>, punct: Option<char>) -> bool {
        match self.pending {
            Pending::None => false,
            Pending::Class { line, parens } => {
                match (w, punct) {
                    (_, Some('(')) => {
                        self.pending = Pending::Class {
                            line,
                            parens: parens + 1,
                        };
                        return true;
                    }
                    (_, Some(')')) if parens > 0 => {
                        self.pending = Pending::Class {
                            line,
                            parens: parens - 1,
                        };
                        return true;
                    }
                    _ if parens > 0 => return true,
                    (_, Some(';')) | (Some("of"), _) => {}
                    _ => self.open_at(cx, line, "class", true),
                }
                self.pending = Pending::None;
                false
            }
            Pending::Begin(line) => {
                self.pending = Pending::None;
                if matches!(w, Some("tran" | "transaction" | "distributed")) || punct == Some(';') {
                    return false;
                }
                self.open_at(cx, line, "begin", true);
                false
            }
            Pending::If(line) => match (w, punct) {
                (Some("then"), _) => {
                    self.pending = Pending::None;
                    self.open_at(cx, line, "if", true);
                    true
                }
                (
                    Some(
                        "begin" | "select" | "insert" | "update" | "delete" | "set" | "exec"
                        | "execute" | "print" | "return" | "raiserror" | "throw" | "goto" | "break"
                        | "continue" | "drop" | "create" | "alter",
                    ),
                    _,
                )
                | (_, Some(';')) => {
                    self.pending = Pending::None;
                    false
                }
                _ => false,
            },
            Pending::While(line) => match (w, punct) {
                (Some("do"), _) => {
                    self.pending = Pending::None;
                    self.open_at(cx, line, "while", true);
                    true
                }
                (Some("loop" | "begin"), _) | (_, Some(';')) => {
                    self.pending = Pending::None;
                    false
                }
                _ => false,
            },
            Pending::Is(line) => {
                self.pending = Pending::None;
                let cancel = matches!(w, Some("new" | "separate" | "abstract" | "null"))
                    || matches!(punct, Some('(' | '<'));
                if !cancel {
                    // a declarative part, whose `begin` opens nothing
                    self.open_at(cx, line, "is", false);
                }
                false
            }
        }
    }

    /// `begin` in Ada and VHDL: the body of what `is` opened, or a block.
    fn begin(&mut self, cx: &mut Cx) {
        match self.stack.last_mut() {
            Some((_, begun @ false)) => *begun = true,
            _ => self.open(cx, "begin"),
        }
    }
}

/// The `&'static str` of a keyword in `list`.
fn find(list: &[&'static str], w: &str) -> Option<&'static str> {
    list.iter().copied().find(|k| *k == w)
}

impl Folder for Keywords {
    fn word(&mut self, cx: &mut Cx, w: &str) {
        if self.settle(cx, Some(w), None) {
            return;
        }
        let after_close = std::mem::take(&mut self.after_close);
        if after_close && self.k.after_close.contains(&w) {
            return;
        }
        if let Some(n) = self.since_def.as_mut() {
            *n += 1;
            if *n == 1 {
                // the name of the method
                return;
            }
        }
        // a member (`x.end`), not a keyword
        if cx.after('.') && !cx.space_before {
            return;
        }
        let q = self.k.quirk;
        match q {
            Quirk::Ruby => {
                // a symbol (`:end`) or a key (`end:`)
                if (cx.after(':') && !cx.space_before) || cx.next_adj == Some(':') {
                    return;
                }
            }
            Quirk::Matlab if self.parens > 0 => return,
            _ => {}
        }
        if let Some(c) = find(self.k.close, w) {
            if self.at_pos(cx) {
                let _ = c;
                self.close(cx);
                return;
            }
        }
        match q {
            Quirk::Sql => match w {
                "begin" => {
                    self.pending = Pending::Begin(cx.line);
                    return;
                }
                "if" => {
                    self.pending = Pending::If(cx.line);
                    return;
                }
                "while" => {
                    self.pending = Pending::While(cx.line);
                    return;
                }
                "package"
                    if cx.after_word(&["create", "replace", "editionable", "noneditionable"]) =>
                {
                    self.open(cx, "package");
                    return;
                }
                _ => {}
            },
            Quirk::Ada | Quirk::Vhdl => {
                let units: &[&str] = if q == Quirk::Ada {
                    &[
                        "procedure",
                        "function",
                        "package",
                        "task",
                        "protected",
                        "entry",
                    ]
                } else {
                    &[
                        "entity",
                        "architecture",
                        "package",
                        "configuration",
                        "function",
                        "procedure",
                    ]
                };
                if units.contains(&w) && !(q == Quirk::Vhdl && cx.after(':')) {
                    self.unit = true;
                    // VHDL's `protected` is a type, Ada's a unit
                    return;
                }
                match w {
                    "is" if self.parens == 0 => {
                        if self.unit {
                            self.unit = false;
                            self.pending = Pending::Is(cx.line);
                        }
                        self.cond = false;
                        return;
                    }
                    "begin" => {
                        self.unit = false;
                        self.begin(cx);
                        return;
                    }
                    _ => {}
                }
                if q == Quirk::Ada {
                    if matches!(w, "if" | "case") && cx.after('(') {
                        return;
                    }
                    if w == "record" && cx.after_word(&["null"]) {
                        return;
                    }
                    if w == "declare" {
                        self.open_at(cx, cx.line, "declare", false);
                        return;
                    }
                } else {
                    match w {
                        "process" | "block" => {
                            self.open_at(
                                cx,
                                cx.line,
                                if w == "block" { "block" } else { "process" },
                                false,
                            );
                            return;
                        }
                        "component" if !cx.after(':') => {
                            self.open(cx, "component");
                            return;
                        }
                        "if" | "case" => {
                            self.cond = true;
                            self.open_at(cx, cx.line, if w == "if" { "if" } else { "case" }, false);
                            return;
                        }
                        "elsif" | "else" => {
                            self.cond = true;
                            return;
                        }
                        "then" => {
                            self.cond = false;
                            return;
                        }
                        "generate" => {
                            if !std::mem::take(&mut self.cond) {
                                self.open_at(cx, cx.line, "generate", false);
                            }
                            return;
                        }
                        _ => {}
                    }
                }
            }
            Quirk::Verilog => {
                if matches!(w, "extern" | "pure" | "import" | "export" | "typedef") {
                    self.no_body = true;
                }
                if matches!(w, "function" | "task" | "class" | "property" | "sequence")
                    && (self.no_body
                        || cx.after_word(&["assert", "assume", "cover", "expect", "restrict"]))
                {
                    return;
                }
                if w == "fork" && cx.after_word(&["wait", "disable"]) {
                    return;
                }
                if w == "interface" && cx.after_word(&["virtual"]) {
                    return;
                }
            }
            Quirk::Pascal => match w {
                "class" | "object" | "interface" => {
                    if cx.after('=') {
                        self.pending = Pending::Class {
                            line: cx.line,
                            parens: 0,
                        };
                    }
                    return;
                }
                "record" if !(cx.after('=') || cx.after(':') || cx.after_word(&["packed"])) => {
                    return;
                }
                "case" if self.top() == Some("record") => return,
                _ => {}
            },
            Quirk::Ruby => match w {
                "if" | "unless" | "while" | "until" | "for" => {
                    let statement = cx.first()
                        || matches!(
                            cx.prev,
                            Prev::Punct(
                                '=' | '(' | '[' | '{' | ',' | ';' | '|' | '&' | '!' | '?' | ':'
                            )
                        )
                        || cx.after_word(&["and", "or", "not", "then", "do", "else", "begin"]);
                    if !statement {
                        return;
                    }
                    if matches!(w, "while" | "until" | "for") {
                        self.loop_line = Some(cx.line);
                    }
                }
                "do" if self.loop_line == Some(cx.line) => {
                    self.loop_line = None;
                    return;
                }
                "def" => {
                    self.since_def = Some(0);
                }
                _ => {}
            },
            Quirk::Matlab => {
                if matches!(w, "properties" | "methods" | "events" | "enumeration")
                    && self.top() != Some("classdef")
                {
                    return;
                }
            }
            Quirk::Erlang => {
                if w == "fun" && cx.next != Some('(') {
                    return;
                }
            }
            Quirk::Sas => {
                if matches!(w, "then" | "else" | "%then" | "%else") {
                    self.after_then = true;
                    return;
                }
            }
            Quirk::Tex => {
                if w.starts_with("\\start") && w.len() > 6 {
                    self.open(cx, "start");
                    return;
                }
                if w.starts_with("\\stop") && w.len() > 5 {
                    self.close(cx);
                    return;
                }
            }
            Quirk::None | Quirk::Lua | Quirk::Shell => {}
        }
        if let Some(o) = find(self.k.open, w) {
            if self.at_pos(cx) {
                self.open(cx, o);
            }
        }
        if q == Quirk::Sas {
            self.after_then = false;
        }
    }

    fn punct(&mut self, cx: &mut Cx, c: char) {
        if self.settle(cx, None, Some(c)) {
            return;
        }
        self.after_close = false;
        if let Some(n) = self.since_def {
            // Ruby's endless method: `def name(args) = value`
            if c == '=' && !matches!(cx.next_adj, Some('=' | '~' | '>')) {
                let endless =
                    (n >= 1 && cx.prev == Prev::Punct(')')) || (n == 1 && cx.space_before);
                if endless && self.top() == Some("def") {
                    cx.close();
                    self.stack.pop();
                    self.since_def = None;
                    return;
                }
            }
            // an operator right after `def` is the method's name
            let operator = "=[]+-*/<>!~%&|^".contains(c);
            if n > 0 || !operator {
                self.since_def = Some(n + 1);
            }
        }
        match c {
            '(' | '[' | '{' => self.parens += 1,
            ')' | ']' | '}' => self.parens = (self.parens - 1).max(0),
            ';' if self.parens == 0 => {
                self.unit = false;
                self.no_body = false;
                self.cond = false;
            }
            '>' if cx.prev == Prev::Punct('=') => self.cond = false,
            _ => {}
        }
        if self.k.quirk == Quirk::Sas && c == ';' {
            self.after_then = false;
        }
        let (open, close) = self.k.chars;
        if open.contains(c) {
            self.open(cx, "char");
        } else if close.contains(c) {
            cx.close();
            self.stack.pop();
        }
    }

    fn atom(&mut self, cx: &mut Cx) {
        self.settle(cx, None, Some('"'));
        self.after_close = false;
    }

    fn line_end(&mut self, cx: &mut Cx) {
        if let Pending::Begin(_) = self.pending {
            self.settle(cx, None, None);
        }
        self.after_close = false;
        self.loop_line = None;
        self.since_def = None;
    }
}

// ----- BASIC statements --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Vb,
    AutoIt,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    W(String),
    P(char),
    A,
}

pub struct Basic {
    flavor: Flavor,
    stmt: Vec<Tok>,
    stmt_line: usize,
    stack: Vec<String>,
    /// AutoIt's `#cs ... #ce`.
    in_comment: bool,
}

impl Basic {
    pub fn new(flavor: Flavor) -> Self {
        Basic {
            flavor,
            stmt: Vec::new(),
            stmt_line: 0,
            stack: Vec::new(),
            in_comment: false,
        }
    }

    fn push(&mut self, cx: &Cx, t: Tok) {
        if self.stmt.is_empty() {
            self.stmt_line = cx.line;
        }
        self.stmt.push(t);
    }

    fn end_statement(&mut self, cx: &mut Cx) {
        let stmt = std::mem::take(&mut self.stmt);
        self.evaluate(cx, &stmt);
    }

    fn evaluate(&mut self, cx: &mut Cx, stmt: &[Tok]) {
        const MODIFIERS: [&str; 26] = [
            "public",
            "private",
            "protected",
            "friend",
            "shared",
            "static",
            "overrides",
            "overridable",
            "notoverridable",
            "overloads",
            "shadows",
            "partial",
            "readonly",
            "writeonly",
            "default",
            "widening",
            "narrowing",
            "async",
            "iterator",
            "mustinherit",
            "notinheritable",
            "custom",
            "global",
            "local",
            "dim",
            "extern",
        ];
        const NO_BODY: [&str; 5] = [
            "mustoverride",
            "declare",
            "declarec",
            "delegate",
            "declaredll",
        ];
        let line = self.stmt_line;
        let mut toks = stmt;
        // <Attributes>
        if toks.first() == Some(&Tok::P('<')) {
            match toks.iter().position(|t| *t == Tok::P('>')) {
                Some(p) => toks = &toks[p + 1..],
                None => return,
            }
        }
        let mut mods: Vec<&str> = Vec::new();
        while let Some(Tok::W(w)) = toks.first() {
            if MODIFIERS.contains(&w.as_str()) || NO_BODY.contains(&w.as_str()) {
                mods.push(w);
                toks = &toks[1..];
            } else {
                break;
            }
        }
        let word = |i: usize| match toks.get(i) {
            Some(Tok::W(w)) => w.as_str(),
            _ => "",
        };
        let w0 = word(0);
        let w1 = word(1);
        if w0.is_empty() {
            return;
        }
        if self.in_comment {
            if matches!(w0, "#ce" | "#comments-end") {
                self.in_comment = false;
                cx.close_at(line);
            }
            return;
        }
        if w0 == "rem" {
            return;
        }
        let close = |s: &mut Self, cx: &mut Cx| {
            cx.close_at(line);
            s.stack.pop();
        };
        let open = |s: &mut Self, cx: &mut Cx, w: &str| {
            cx.open_at(line);
            s.stack.push(w.to_string());
        };
        // closers
        const END_BLOCKS: &[&str] = &[
            "sub",
            "function",
            "property",
            "class",
            "module",
            "structure",
            "enum",
            "interface",
            "namespace",
            "select",
            "if",
            "with",
            "try",
            "synclock",
            "using",
            "get",
            "set",
            "operator",
            "event",
            "type",
            "addhandler",
            "removehandler",
            "raiseevent",
            "while",
            "union",
            "scope",
            "region",
            "constructor",
            "destructor",
        ];
        let next_is = |c: char| toks.get(1) == Some(&Tok::P(c));
        if (w0 == "end" || w0 == "#end") && END_BLOCKS.contains(&w1) {
            close(self, cx);
            return;
        }
        if matches!(w0, "next" | "loop" | "wend" | "until" | "forever") {
            close(self, cx);
            return;
        }
        if w0.starts_with("#end")
            || (w0.starts_with("end") && w0.len() > 3 && !next_is('=') && !next_is('('))
            || w0 == "compilerendif"
            || w0 == "compilerendselect"
        {
            close(self, cx);
            return;
        }
        if mods.iter().any(|m| NO_BODY.contains(m)) {
            return;
        }
        let in_interface = self.stack.last().is_some_and(|s| s == "interface");
        let has_word = |w: &str| toks.iter().any(|t| *t == Tok::W(w.to_string()));
        match w0 {
            "#cs" | "#comments-start" if self.flavor == Flavor::AutoIt => {
                self.in_comment = true;
                cx.open_at(line);
            }
            "sub" | "function" | "func" | "procedure" | "procedurec" | "proceduredll"
            | "procedurecdll" | "operator" | "constructor" | "destructor" => {
                if !in_interface {
                    open(self, cx, w0);
                }
            }
            "property" => {
                let vba = matches!(w1, "get" | "let" | "set");
                if !in_interface && (vba || toks.contains(&Tok::P('('))) {
                    open(self, cx, w0);
                }
            }
            "get" | "set" | "addhandler" | "removehandler" | "raiseevent"
                if self.flavor == Flavor::Vb =>
            {
                if toks.len() == 1 || next_is('(') {
                    open(self, cx, w0);
                }
            }
            "event" => {
                if mods.contains(&"custom") {
                    open(self, cx, w0);
                }
            }
            "type" => {
                if !has_word("as") && !next_is('(') {
                    open(self, cx, w0);
                }
            }
            "select" => {
                if self.flavor != Flavor::Vb || w1 == "case" {
                    open(self, cx, w0);
                }
            }
            "if" | "#if" => {
                let then = toks.iter().rposition(|t| *t == Tok::W("then".into()));
                if then.is_none_or(|p| p + 1 == toks.len()) {
                    open(self, cx, w0);
                }
            }
            "class" | "module" | "structure" | "interface" | "namespace" | "enum"
            | "enumeration" | "union" | "scope" | "macro" | "declaremodule" | "datasection"
            | "import" | "importc" | "compilerif" | "compilerselect" | "with" | "try"
            | "synclock" | "using" | "do" | "for" | "foreach" | "while" | "repeat" | "switch"
            | "block" | "#region" | "#ifdef" | "#ifndef" | "#macro" => {
                open(self, cx, w0);
            }
            _ => {}
        }
    }
}

impl Folder for Basic {
    fn word(&mut self, cx: &mut Cx, w: &str) {
        self.push(cx, Tok::W(w.to_string()));
    }
    fn punct(&mut self, cx: &mut Cx, c: char) {
        // `:` separates statements, but not in `:=` or `::`
        if c == ':' && !matches!(cx.next_adj, Some('=' | ':')) && cx.prev != Prev::Punct(':') {
            // a label (`Foo:`) is a statement of its own
            self.end_statement(cx);
            return;
        }
        self.push(cx, Tok::P(c));
    }
    fn atom(&mut self, cx: &mut Cx) {
        self.push(cx, Tok::A);
    }
    fn line_end(&mut self, cx: &mut Cx) {
        // a line ending in ` _` goes on
        if self.stmt.last() == Some(&Tok::W("_".into())) {
            self.stmt.pop();
            return;
        }
        self.end_statement(cx);
    }
    fn finish(&mut self, cx: &mut Cx) {
        self.end_statement(cx);
    }
}

// ----- Fortran ----------------------------------------------------------------

pub struct Fortran {
    fixed: bool,
    stmt: Vec<Tok>,
    stmt_line: usize,
    /// The labels of `do 10 i = ...` loops.
    labels: Vec<String>,
    stack: Vec<&'static str>,
    /// The first token of this line is the continuation mark.
    skip_first: bool,
    /// This line goes on the statement before.
    continues: bool,
}

impl Fortran {
    pub fn new(fixed: bool) -> Self {
        Fortran {
            fixed,
            stmt: Vec::new(),
            stmt_line: 0,
            labels: Vec::new(),
            stack: Vec::new(),
            skip_first: false,
            continues: false,
        }
    }

    fn push(&mut self, cx: &Cx, t: Tok) {
        if self.skip_first && cx.first() {
            self.skip_first = false;
            if self.fixed || t == Tok::P('&') {
                return;
            }
        }
        if self.stmt.is_empty() {
            self.stmt_line = cx.line;
        }
        self.stmt.push(t);
    }

    fn end_statement(&mut self, cx: &mut Cx) {
        let stmt = std::mem::take(&mut self.stmt);
        if !stmt.is_empty() {
            self.evaluate(cx, &stmt);
        }
    }

    fn evaluate(&mut self, cx: &mut Cx, stmt: &[Tok]) {
        let line = self.stmt_line;
        let mut toks = stmt;
        // a statement label ends the `do` loops that wait for it
        if let Some(Tok::W(w)) = toks.first() {
            if w.chars().all(|c| c.is_ascii_digit()) {
                let n = self.labels.iter().filter(|l| *l == w).count();
                self.labels.retain(|l| l != w);
                for _ in 0..n {
                    cx.close_at(line);
                    self.stack.pop();
                }
                toks = &toks[1..];
            }
        }
        // a construct name (`outer: do`)
        if let (Some(Tok::W(_)), Some(Tok::P(':'))) = (toks.first(), toks.get(1)) {
            if toks.get(2) != Some(&Tok::P(':')) {
                toks = &toks[2..];
            }
        }
        let word = |i: usize| match toks.get(i) {
            Some(Tok::W(w)) => w.as_str(),
            _ => "",
        };
        let w0 = word(0);
        let w1 = word(1);
        const END_WORDS: [&str; 20] = [
            "enddo",
            "endif",
            "endselect",
            "endwhere",
            "endforall",
            "endfunction",
            "endsubroutine",
            "endmodule",
            "endsubmodule",
            "endprogram",
            "endtype",
            "endinterface",
            "endblock",
            "endblockdata",
            "endassociate",
            "endcritical",
            "endenum",
            "endteam",
            "endprocedure",
            "endenumeration",
        ];
        let open = |s: &mut Self, cx: &mut Cx, w: &'static str| {
            cx.open_at(line);
            s.stack.push(w);
        };
        if w0 == "end" || END_WORDS.contains(&w0) {
            cx.close_at(line);
            self.stack.pop();
            return;
        }
        // the statement after balanced parentheses at `from`
        let after_parens = |from: usize| -> usize {
            let mut depth = 0;
            for (i, t) in toks.iter().enumerate().skip(from) {
                match t {
                    Tok::P('(') => depth += 1,
                    Tok::P(')') => {
                        depth -= 1;
                        if depth == 0 {
                            return toks.len() - i - 1;
                        }
                    }
                    _ => {}
                }
            }
            0
        };
        match w0 {
            "do" => {
                if w1.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                    self.labels.push(w1.to_string());
                }
                open(self, cx, "do");
            }
            "if" => {
                if word(toks.len().saturating_sub(1)) == "then" {
                    open(self, cx, "if");
                }
            }
            "select" => open(self, cx, "select"),
            "where" | "forall" => {
                if after_parens(1) == 0 {
                    open(self, cx, "where");
                }
            }
            "program" | "submodule" | "block" | "blockdata" | "associate" | "critical" | "enum" => {
                open(self, cx, "unit")
            }
            "interface" => open(self, cx, "interface"),
            "abstract" if w1 == "interface" => open(self, cx, "interface"),
            "change" if w1 == "team" => open(self, cx, "unit"),
            "module" if w1 == "procedure" => {
                if self.stack.last() != Some(&"interface") {
                    open(self, cx, "unit");
                }
            }
            "module" if !matches!(w1, "function" | "subroutine") => open(self, cx, "unit"),
            "type" => {
                if toks.get(1) != Some(&Tok::P('(')) && w1 != "is" {
                    open(self, cx, "type");
                }
            }
            _ => {
                // [prefixes] function|subroutine name(...), not an assignment
                let mut depth = 0;
                let assigns = toks.iter().any(|t| match t {
                    Tok::P('(') => {
                        depth += 1;
                        false
                    }
                    Tok::P(')') => {
                        depth -= 1;
                        false
                    }
                    Tok::P('=') => depth == 0,
                    _ => false,
                });
                if w0 != "call"
                    && !assigns
                    && toks
                        .iter()
                        .any(|t| matches!(t, Tok::W(w) if w == "function" || w == "subroutine"))
                {
                    open(self, cx, "unit");
                }
            }
        }
    }
}

impl Folder for Fortran {
    fn line_start(&mut self, cx: &mut Cx, text: &[char]) {
        let comment = self.fixed && matches!(text.first(), Some('c' | 'C' | '*' | '!'));
        let blank = text.iter().all(|c| c.is_whitespace());
        if comment || blank {
            self.skip_first = false;
            return;
        }
        let continues = if self.fixed {
            text.len() > 5
                && !matches!(text[5], ' ' | '0' | '\t')
                && text[..5].iter().all(|c| *c == ' ')
        } else {
            self.continues
        };
        if !continues {
            self.end_statement(cx);
        }
        self.skip_first = continues;
        self.continues = false;
    }
    fn word(&mut self, cx: &mut Cx, w: &str) {
        self.push(cx, Tok::W(w.to_string()));
    }
    fn punct(&mut self, cx: &mut Cx, c: char) {
        if c == ';' {
            self.end_statement(cx);
            return;
        }
        self.push(cx, Tok::P(c));
    }
    fn atom(&mut self, cx: &mut Cx) {
        self.push(cx, Tok::A);
    }
    fn line_end(&mut self, _cx: &mut Cx) {
        if !self.fixed && self.stmt.last() == Some(&Tok::P('&')) {
            self.stmt.pop();
            self.continues = true;
        }
    }
    fn finish(&mut self, cx: &mut Cx) {
        self.end_statement(cx);
    }
}

// ----- TOML -------------------------------------------------------------------

/// TOML: tables (`[a]`, `[[a]]`) are sections; arrays and inline tables
/// over lines fold inside them.
#[derive(Default)]
pub struct Toml {
    pub headers: Vec<usize>,
    depth: i32,
    in_header: bool,
}

impl Folder for Toml {
    fn punct(&mut self, cx: &mut Cx, c: char) {
        if c == '[' && cx.first() && self.depth == 0 {
            self.headers.push(cx.line);
            self.in_header = true;
            return;
        }
        if self.in_header {
            return;
        }
        match c {
            '[' | '{' => {
                self.depth += 1;
                cx.open();
            }
            ']' | '}' => {
                self.depth = (self.depth - 1).max(0);
                cx.close();
            }
            _ => {}
        }
    }
    fn line_end(&mut self, _cx: &mut Cx) {
        self.in_header = false;
    }
}

// ----- Makefile ---------------------------------------------------------------

/// Makefiles: `ifeq ... endif`, `define ... endef`, and a rule's recipe
/// (its tab-indented lines) under the rule.
#[derive(Default)]
pub struct Makefile {
    /// The rule whose recipe is going on, and its last line.
    rule: Option<(usize, usize)>,
    this_rule: bool,
    recipe_line: bool,
}

impl Makefile {
    fn end_rule(&mut self, cx: &mut Cx) {
        if let Some((a, b)) = self.rule.take() {
            if b > a {
                cx.open_at(a);
                cx.close_at(b);
            }
        }
    }
}

impl Folder for Makefile {
    fn line_start(&mut self, cx: &mut Cx, text: &[char]) {
        self.recipe_line = text.first() == Some(&'\t');
        let blank = text.iter().all(|c| c.is_whitespace());
        if self.recipe_line && !blank {
            if let Some((_, b)) = self.rule.as_mut() {
                *b = cx.line;
            }
        } else if !blank {
            self.end_rule(cx);
        }
        // a rule: `targets: prerequisites`, not `x := y`, `x ::= y`
        let s: String = text.iter().collect();
        let t = s.trim_start();
        self.this_rule = !self.recipe_line
            && !t.starts_with('#')
            && t.find(':').is_some_and(|p| {
                let rest = &t[p..];
                !rest.starts_with(":=")
                    && !rest.starts_with("::=")
                    && !t[..p].contains('=')
                    && !t[..p].contains("$(")
            });
    }
    fn word(&mut self, cx: &mut Cx, w: &str) {
        if self.recipe_line || !cx.first() {
            return;
        }
        match w {
            "ifeq" | "ifneq" | "ifdef" | "ifndef" | "define" => cx.open(),
            "endif" | "endef" => cx.close(),
            _ => {}
        }
    }
    fn line_end(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.this_rule) {
            self.end_rule(cx);
            self.rule = Some((cx.line, cx.line));
        }
    }
    fn finish(&mut self, cx: &mut Cx) {
        self.end_rule(cx);
    }
}

// ----- sections ---------------------------------------------------------------

/// The rank of each line that heads a section (0 the outermost).
pub fn section_ranks(kind: Sections, lines: &[&str]) -> Vec<Option<u32>> {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let l = l.trim_end_matches('\r');
            let t = l.trim();
            match kind {
                Sections::Ini | Sections::Registry => {
                    (t.starts_with('[') && t.contains(']')).then_some(0)
                }
                Sections::Diff => {
                    if l.starts_with("diff ") || l.starts_with("Index: ") {
                        Some(0)
                    } else if l.starts_with("--- ")
                        && lines.get(i + 1).is_some_and(|n| n.starts_with("+++ "))
                    {
                        Some(1)
                    } else if l.starts_with("@@") {
                        Some(2)
                    } else {
                        None
                    }
                }
                Sections::Cobol => {
                    // fixed form: an indicator in column 7 comments the line out
                    let comment = t.starts_with("*>")
                        || l.chars().nth(6).is_some_and(|c| c == '*' || c == '/');
                    let u = t.to_uppercase();
                    let words: Vec<&str> = u
                        .split(|c: char| c.is_whitespace() || c == '.')
                        .filter(|w| !w.is_empty())
                        .collect();
                    if comment {
                        None
                    } else if words.get(1) == Some(&"DIVISION") {
                        Some(0)
                    } else if words.get(1) == Some(&"SECTION") && u.trim_end().ends_with('.') {
                        Some(1)
                    } else {
                        None
                    }
                }
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "fold_lang_tests.rs"]
mod tests;
