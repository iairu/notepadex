//! The languages of Notepad++: the Language menu, file extension detection
//! and the names shown in the status bar.
//!
//! The table is generated from Notepad++'s own sources: the names and
//! descriptions from `ScintillaEditView.cpp` (`_langNameInfoArray`), the
//! menu commands from `Notepad_plus::menuID2LangType` and the extensions
//! from `langs.model.xml`, in that file's order (the first language that
//! claims an extension wins, as in Notepad++). `lsp_id` is the language
//! identifier sent to a language server (the LSP spec's list where it has
//! one).
//!
//! After them come the languages Notepad++ has no entry for: Markdown,
//! Kotlin, Zig, Vue... Their `lang_type` is `EXTERNAL`, as Notepad++ knows
//! a language that a plugin brings.

use std::path::Path;

/// Notepad++'s `enum LangType` (`Notepad_plus_msgs.h`), the numbers plugins
/// see through `NPPM_GETCURRENTLANGTYPE`.
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum LangType {
    TEXT,
    PHP,
    C,
    CPP,
    CS,
    OBJC,
    JAVA,
    RC,
    HTML,
    XML,
    MAKEFILE,
    PASCAL,
    BATCH,
    INI,
    ASCII,
    USER,
    ASP,
    SQL,
    VB,
    JS_EMBEDDED,
    CSS,
    PERL,
    PYTHON,
    LUA,
    TEX,
    FORTRAN,
    BASH,
    FLASH,
    NSIS,
    TCL,
    LISP,
    SCHEME,
    ASM,
    DIFF,
    PROPS,
    PS,
    RUBY,
    SMALLTALK,
    VHDL,
    KIX,
    AU3,
    CAML,
    ADA,
    VERILOG,
    MATLAB,
    HASKELL,
    INNO,
    SEARCHRESULT,
    CMAKE,
    YAML,
    COBOL,
    GUI4CLI,
    D,
    POWERSHELL,
    R,
    JSP,
    COFFEESCRIPT,
    JSON,
    JAVASCRIPT,
    FORTRAN_77,
    BAANC,
    SREC,
    IHEX,
    TEHEX,
    SWIFT,
    ASN1,
    AVS,
    BLITZBASIC,
    PUREBASIC,
    FREEBASIC,
    CSOUND,
    ERLANG,
    ESCRIPT,
    FORTH,
    LATEX,
    MMIXAL,
    NIM,
    NNCRONTAB,
    OSCRIPT,
    REBOL,
    REGISTRY,
    RUST,
    SPICE,
    TXT2TAGS,
    VISUALPROLOG,
    TYPESCRIPT,
    JSON5,
    MSSQL,
    GDSCRIPT,
    HOLLYWOOD,
    GOLANG,
    RAKU,
    TOML,
    SAS,
    ERRORLIST,
    ESCSEQ,
    STTXT,
    EXTERNAL,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// Name in `langs.xml` / `stylers.xml` ("cpp", "javascript.js").
    pub name: &'static str,
    /// Language menu entry ("C++").
    pub short_name: &'static str,
    /// Status bar text ("C++ source file").
    pub long_name: &'static str,
    pub lang_type: LangType,
    /// The Language menu command that selects it.
    pub menu_id: Option<&'static str>,
    pub extensions: &'static [&'static str],
    /// LSP `languageId`.
    pub lsp_id: &'static str,
}

#[rustfmt::skip]
pub static LANGUAGES: &[Language] = &[
    Language { name: "normal", short_name: "Normal text", long_name: "Normal text file", lang_type: LangType::TEXT, menu_id: Some("IDM_LANG_TEXT"), extensions: &["txt"], lsp_id: "plaintext" },
    Language { name: "actionscript", short_name: "ActionScript", long_name: "Flash ActionScript file", lang_type: LangType::FLASH, menu_id: Some("IDM_LANG_FLASH"), extensions: &["as", "mx"], lsp_id: "actionscript" },
    Language { name: "ada", short_name: "Ada", long_name: "Ada file", lang_type: LangType::ADA, menu_id: Some("IDM_LANG_ADA"), extensions: &["ada", "ads", "adb"], lsp_id: "ada" },
    Language { name: "asm", short_name: "Assembly", long_name: "Assembly language source file", lang_type: LangType::ASM, menu_id: Some("IDM_LANG_ASM"), extensions: &["asm"], lsp_id: "asm" },
    Language { name: "asn1", short_name: "ASN.1", long_name: "Abstract Syntax Notation One file", lang_type: LangType::ASN1, menu_id: Some("IDM_LANG_ASN1"), extensions: &["mib"], lsp_id: "asn1" },
    Language { name: "asp", short_name: "ASP", long_name: "Active Server Pages script file", lang_type: LangType::ASP, menu_id: Some("IDM_LANG_ASP"), extensions: &["asp", "aspx"], lsp_id: "aspnetcorerazor" },
    Language { name: "autoit", short_name: "AutoIt", long_name: "AutoIt", lang_type: LangType::AU3, menu_id: Some("IDM_LANG_AU3"), extensions: &["au3"], lsp_id: "autoit" },
    Language { name: "avs", short_name: "AviSynth", long_name: "AviSynth scripts files", lang_type: LangType::AVS, menu_id: Some("IDM_LANG_AVS"), extensions: &["avs", "avsi"], lsp_id: "avisynth" },
    Language { name: "baanc", short_name: "BaanC", long_name: "BaanC File", lang_type: LangType::BAANC, menu_id: Some("IDM_LANG_BAANC"), extensions: &["bc", "cln"], lsp_id: "baanc" },
    Language { name: "bash", short_name: "Shell", long_name: "Unix script file", lang_type: LangType::BASH, menu_id: Some("IDM_LANG_BASH"), extensions: &["bash", "sh", "bsh", "csh", "bash_profile", "bashrc", "profile"], lsp_id: "shellscript" },
    Language { name: "batch", short_name: "Batch", long_name: "Batch file", lang_type: LangType::BATCH, menu_id: Some("IDM_LANG_BATCH"), extensions: &["bat", "cmd", "nt"], lsp_id: "bat" },
    Language { name: "blitzbasic", short_name: "BlitzBasic", long_name: "BlitzBasic file", lang_type: LangType::BLITZBASIC, menu_id: Some("IDM_LANG_BLITZBASIC"), extensions: &["bb"], lsp_id: "blitzbasic" },
    Language { name: "c", short_name: "C", long_name: "C source file", lang_type: LangType::C, menu_id: Some("IDM_LANG_C"), extensions: &["c", "lex"], lsp_id: "c" },
    Language { name: "caml", short_name: "CAML", long_name: "Categorical Abstract Machine Language", lang_type: LangType::CAML, menu_id: Some("IDM_LANG_CAML"), extensions: &["ml", "mli", "sml", "thy"], lsp_id: "ocaml" },
    Language { name: "cmake", short_name: "CMake", long_name: "CMake file", lang_type: LangType::CMAKE, menu_id: Some("IDM_LANG_CMAKE"), extensions: &["cmake"], lsp_id: "cmake" },
    Language { name: "cobol", short_name: "COBOL", long_name: "COmmon Business Oriented Language", lang_type: LangType::COBOL, menu_id: Some("IDM_LANG_COBOL"), extensions: &["cbl", "cbd", "cdb", "cdc", "cob", "cpy", "copy", "lst"], lsp_id: "cobol" },
    Language { name: "csound", short_name: "Csound", long_name: "Csound file", lang_type: LangType::CSOUND, menu_id: Some("IDM_LANG_CSOUND"), extensions: &["orc", "sco", "csd"], lsp_id: "csound" },
    Language { name: "coffeescript", short_name: "CoffeeScript", long_name: "CoffeeScript file", lang_type: LangType::COFFEESCRIPT, menu_id: Some("IDM_LANG_COFFEESCRIPT"), extensions: &["coffee", "litcoffee"], lsp_id: "coffeescript" },
    Language { name: "cpp", short_name: "C++", long_name: "C++ source file", lang_type: LangType::CPP, menu_id: Some("IDM_LANG_CPP"), extensions: &["cpp", "cxx", "cc", "h", "hh", "hpp", "hxx", "ino"], lsp_id: "cpp" },
    Language { name: "cs", short_name: "C#", long_name: "C# source file", lang_type: LangType::CS, menu_id: Some("IDM_LANG_CS"), extensions: &["cs"], lsp_id: "csharp" },
    Language { name: "css", short_name: "CSS", long_name: "Cascade Style Sheets File", lang_type: LangType::CSS, menu_id: Some("IDM_LANG_CSS"), extensions: &["css"], lsp_id: "css" },
    Language { name: "d", short_name: "D", long_name: "D programming language", lang_type: LangType::D, menu_id: Some("IDM_LANG_D"), extensions: &["d"], lsp_id: "d" },
    Language { name: "diff", short_name: "Diff", long_name: "Diff file", lang_type: LangType::DIFF, menu_id: Some("IDM_LANG_DIFF"), extensions: &["diff", "patch"], lsp_id: "diff" },
    Language { name: "erlang", short_name: "Erlang", long_name: "Erlang file", lang_type: LangType::ERLANG, menu_id: Some("IDM_LANG_ERLANG"), extensions: &["erl", "hrl"], lsp_id: "erlang" },
    Language { name: "errorlist", short_name: "ErrorList", long_name: "ErrorList file", lang_type: LangType::ERRORLIST, menu_id: Some("IDM_LANG_ERRORLIST"), extensions: &["err"], lsp_id: "errorlist" },
    Language { name: "escseq", short_name: "EscapeSequence (ANSI)", long_name: "Escape Sequence (ANSI) file", lang_type: LangType::ESCSEQ, menu_id: Some("IDM_LANG_ESCSEQ"), extensions: &["ans"], lsp_id: "ansi" },
    Language { name: "escript", short_name: "ESCRIPT", long_name: "ESCRIPT file", lang_type: LangType::ESCRIPT, menu_id: Some("IDM_LANG_ESCRIPT"), extensions: &["src", "em"], lsp_id: "escript" },
    Language { name: "forth", short_name: "Forth", long_name: "Forth file", lang_type: LangType::FORTH, menu_id: Some("IDM_LANG_FORTH"), extensions: &["forth"], lsp_id: "forth" },
    Language { name: "fortran", short_name: "Fortran free form", long_name: "Fortran free form source file", lang_type: LangType::FORTRAN, menu_id: Some("IDM_LANG_FORTRAN"), extensions: &["f", "for", "f90", "f95", "f2k", "f23"], lsp_id: "fortran" },
    Language { name: "fortran77", short_name: "Fortran fixed form", long_name: "Fortran fixed form source file", lang_type: LangType::FORTRAN_77, menu_id: Some("IDM_LANG_FORTRAN_77"), extensions: &["f77"], lsp_id: "fortran" },
    Language { name: "freebasic", short_name: "FreeBasic", long_name: "FreeBasic file", lang_type: LangType::FREEBASIC, menu_id: Some("IDM_LANG_FREEBASIC"), extensions: &["bas", "bi"], lsp_id: "freebasic" },
    Language { name: "go", short_name: "Go", long_name: "Go source file", lang_type: LangType::GOLANG, menu_id: Some("IDM_LANG_GOLANG"), extensions: &["go"], lsp_id: "go" },
    Language { name: "gui4cli", short_name: "Gui4Cli", long_name: "Gui4Cli file", lang_type: LangType::GUI4CLI, menu_id: Some("IDM_LANG_GUI4CLI"), extensions: &["gui"], lsp_id: "gui4cli" },
    Language { name: "haskell", short_name: "Haskell", long_name: "Haskell", lang_type: LangType::HASKELL, menu_id: Some("IDM_LANG_HASKELL"), extensions: &["hs", "lhs", "las"], lsp_id: "haskell" },
    Language { name: "hollywood", short_name: "Hollywood", long_name: "Hollywood script", lang_type: LangType::HOLLYWOOD, menu_id: Some("IDM_LANG_HOLLYWOOD"), extensions: &["hws"], lsp_id: "hollywood" },
    Language { name: "html", short_name: "HTML", long_name: "Hyper Text Markup Language file", lang_type: LangType::HTML, menu_id: Some("IDM_LANG_HTML"), extensions: &["html", "htm", "shtml", "shtm", "xhtml", "xht", "hta"], lsp_id: "html" },
    Language { name: "ini", short_name: "ini", long_name: "MS ini file", lang_type: LangType::INI, menu_id: Some("IDM_LANG_INI"), extensions: &["ini", "inf", "url", "wer"], lsp_id: "ini" },
    Language { name: "inno", short_name: "Inno Setup", long_name: "Inno Setup script", lang_type: LangType::INNO, menu_id: Some("IDM_LANG_INNO"), extensions: &["iss"], lsp_id: "innosetup" },
    Language { name: "ihex", short_name: "Intel HEX", long_name: "Intel HEX binary data", lang_type: LangType::IHEX, menu_id: Some("IDM_LANG_IHEX"), extensions: &["hex"], lsp_id: "ihex" },
    Language { name: "java", short_name: "Java", long_name: "Java source file", lang_type: LangType::JAVA, menu_id: Some("IDM_LANG_JAVA"), extensions: &["java"], lsp_id: "java" },
    Language { name: "javascript", short_name: "Embedded JS", long_name: "Embedded JavaScript", lang_type: LangType::JS_EMBEDDED, menu_id: None, extensions: &[], lsp_id: "javascript" },
    Language { name: "javascript.js", short_name: "JavaScript", long_name: "JavaScript file", lang_type: LangType::JAVASCRIPT, menu_id: Some("IDM_LANG_JS"), extensions: &["js", "jsm", "jsx", "mjs"], lsp_id: "javascript" },
    Language { name: "json", short_name: "json", long_name: "JSON file", lang_type: LangType::JSON, menu_id: Some("IDM_LANG_JSON"), extensions: &["json", "excalidraw", "excalidrawlib"], lsp_id: "json" },
    Language { name: "json5", short_name: "json5", long_name: "JSON5 file", lang_type: LangType::JSON5, menu_id: Some("IDM_LANG_JSON5"), extensions: &["json5", "jsonc"], lsp_id: "jsonc" },
    Language { name: "jsp", short_name: "JSP", long_name: "JavaServer Pages script file", lang_type: LangType::JSP, menu_id: Some("IDM_LANG_JSP"), extensions: &["jsp"], lsp_id: "jsp" },
    Language { name: "kix", short_name: "KiXtart", long_name: "KiXtart file", lang_type: LangType::KIX, menu_id: Some("IDM_LANG_KIX"), extensions: &["kix"], lsp_id: "kixtart" },
    Language { name: "lisp", short_name: "Lisp", long_name: "List Processing language file", lang_type: LangType::LISP, menu_id: Some("IDM_LANG_LISP"), extensions: &["lsp", "lisp"], lsp_id: "commonlisp" },
    Language { name: "latex", short_name: "LaTeX", long_name: "LaTeX file", lang_type: LangType::LATEX, menu_id: Some("IDM_LANG_LATEX"), extensions: &["tex", "sty"], lsp_id: "latex" },
    Language { name: "lua", short_name: "Lua", long_name: "Lua source File", lang_type: LangType::LUA, menu_id: Some("IDM_LANG_LUA"), extensions: &["lua"], lsp_id: "lua" },
    Language { name: "makefile", short_name: "Makefile", long_name: "Makefile", lang_type: LangType::MAKEFILE, menu_id: Some("IDM_LANG_MAKEFILE"), extensions: &["mak", "mk"], lsp_id: "makefile" },
    Language { name: "matlab", short_name: "MATLAB", long_name: "MATrix LABoratory", lang_type: LangType::MATLAB, menu_id: Some("IDM_LANG_MATLAB"), extensions: &["m"], lsp_id: "matlab" },
    Language { name: "mssql", short_name: "mssql", long_name: "Microsoft Transact-SQL (SQL Server) file", lang_type: LangType::MSSQL, menu_id: Some("IDM_LANG_MSSQL"), extensions: &["tsql"], lsp_id: "sql" },
    Language { name: "mmixal", short_name: "MMIXAL", long_name: "MMIXAL file", lang_type: LangType::MMIXAL, menu_id: Some("IDM_LANG_MMIXAL"), extensions: &["mms"], lsp_id: "mmixal" },
    Language { name: "nim", short_name: "Nim", long_name: "Nim file", lang_type: LangType::NIM, menu_id: Some("IDM_LANG_NIM"), extensions: &["nim"], lsp_id: "nim" },
    Language { name: "nncrontab", short_name: "Nncrontab", long_name: "extended crontab file", lang_type: LangType::NNCRONTAB, menu_id: Some("IDM_LANG_NNCRONTAB"), extensions: &["tab", "spf"], lsp_id: "crontab" },
    Language { name: "nfo", short_name: "NFO", long_name: "MSDOS Style/ASCII Art", lang_type: LangType::ASCII, menu_id: Some("IDM_LANG_ASCII"), extensions: &["nfo"], lsp_id: "plaintext" },
    Language { name: "nsis", short_name: "NSIS", long_name: "Nullsoft Scriptable Install System script file", lang_type: LangType::NSIS, menu_id: Some("IDM_LANG_NSIS"), extensions: &["nsi", "nsh"], lsp_id: "nsis" },
    Language { name: "oscript", short_name: "OScript", long_name: "OScript source file", lang_type: LangType::OSCRIPT, menu_id: Some("IDM_LANG_OSCRIPT"), extensions: &["osx"], lsp_id: "oscript" },
    Language { name: "objc", short_name: "Objective-C", long_name: "Objective-C source file", lang_type: LangType::OBJC, menu_id: Some("IDM_LANG_OBJC"), extensions: &["mm"], lsp_id: "objective-cpp" },
    Language { name: "pascal", short_name: "Pascal", long_name: "Pascal source file", lang_type: LangType::PASCAL, menu_id: Some("IDM_LANG_PASCAL"), extensions: &["pas", "pp", "p", "inc", "lpr", "dpr"], lsp_id: "pascal" },
    Language { name: "perl", short_name: "Perl", long_name: "Perl source file", lang_type: LangType::PERL, menu_id: Some("IDM_LANG_PERL"), extensions: &["pl", "pm", "plx", "t"], lsp_id: "perl" },
    Language { name: "php", short_name: "PHP", long_name: "PHP Hypertext Preprocessor file", lang_type: LangType::PHP, menu_id: Some("IDM_LANG_PHP"), extensions: &["php", "php3", "php4", "php5", "phps", "phpt", "phtml"], lsp_id: "php" },
    Language { name: "postscript", short_name: "PostScript", long_name: "PostScript file", lang_type: LangType::PS, menu_id: Some("IDM_LANG_PS"), extensions: &["ps"], lsp_id: "postscript" },
    Language { name: "powershell", short_name: "PowerShell", long_name: "Windows PowerShell", lang_type: LangType::POWERSHELL, menu_id: Some("IDM_LANG_POWERSHELL"), extensions: &["ps1", "psm1", "psd1"], lsp_id: "powershell" },
    Language { name: "props", short_name: "Properties file", long_name: "Properties file", lang_type: LangType::PROPS, menu_id: Some("IDM_LANG_PROPS"), extensions: &["properties", "conf", "cf", "cfg", "gitattributes", "gitconfig", "gitmodules", "editorconfig"], lsp_id: "properties" },
    Language { name: "purebasic", short_name: "PureBasic", long_name: "PureBasic file", lang_type: LangType::PUREBASIC, menu_id: Some("IDM_LANG_PUREBASIC"), extensions: &["pb"], lsp_id: "purebasic" },
    Language { name: "python", short_name: "Python", long_name: "Python file", lang_type: LangType::PYTHON, menu_id: Some("IDM_LANG_PYTHON"), extensions: &["py", "pyw", "pyx", "pxd", "pxi", "pyi"], lsp_id: "python" },
    Language { name: "gdscript", short_name: "GDScript", long_name: "GDScript file", lang_type: LangType::GDSCRIPT, menu_id: Some("IDM_LANG_GDSCRIPT"), extensions: &["gd"], lsp_id: "gdscript" },
    Language { name: "r", short_name: "R", long_name: "R programming language", lang_type: LangType::R, menu_id: Some("IDM_LANG_R"), extensions: &["r", "s", "splus"], lsp_id: "r" },
    Language { name: "raku", short_name: "Raku", long_name: "Raku source file", lang_type: LangType::RAKU, menu_id: Some("IDM_LANG_RAKU"), extensions: &["raku", "rakumod", "rakudoc", "rakutest", "p6", "pm6", "pod6", "t6"], lsp_id: "raku" },
    Language { name: "rebol", short_name: "REBOL", long_name: "REBOL file", lang_type: LangType::REBOL, menu_id: Some("IDM_LANG_REBOL"), extensions: &["r2", "r3", "reb"], lsp_id: "rebol" },
    Language { name: "registry", short_name: "registry", long_name: "registry file", lang_type: LangType::REGISTRY, menu_id: Some("IDM_LANG_REGISTRY"), extensions: &["reg"], lsp_id: "reg" },
    Language { name: "rc", short_name: "RC", long_name: "Windows Resource file", lang_type: LangType::RC, menu_id: Some("IDM_LANG_RC"), extensions: &["rc"], lsp_id: "rc" },
    Language { name: "ruby", short_name: "Ruby", long_name: "Ruby file", lang_type: LangType::RUBY, menu_id: Some("IDM_LANG_RUBY"), extensions: &["rb", "rbw"], lsp_id: "ruby" },
    Language { name: "rust", short_name: "Rust", long_name: "Rust file", lang_type: LangType::RUST, menu_id: Some("IDM_LANG_RUST"), extensions: &["rs"], lsp_id: "rust" },
    Language { name: "sas", short_name: "SAS", long_name: "SAS file", lang_type: LangType::SAS, menu_id: Some("IDM_LANG_SAS"), extensions: &["sas"], lsp_id: "sas" },
    Language { name: "scheme", short_name: "Scheme", long_name: "Scheme file", lang_type: LangType::SCHEME, menu_id: Some("IDM_LANG_SCHEME"), extensions: &["scm", "smd", "ss"], lsp_id: "scheme" },
    Language { name: "smalltalk", short_name: "Smalltalk", long_name: "Smalltalk file", lang_type: LangType::SMALLTALK, menu_id: Some("IDM_LANG_SMALLTALK"), extensions: &["st"], lsp_id: "smalltalk" },
    Language { name: "fcST", short_name: "Structured Text", long_name: "IEC 61131-3 Structured Text file", lang_type: LangType::STTXT, menu_id: Some("IDM_LANG_STTXT"), extensions: &["stx"], lsp_id: "structured-text" },
    Language { name: "spice", short_name: "Spice", long_name: "spice file", lang_type: LangType::SPICE, menu_id: Some("IDM_LANG_SPICE"), extensions: &["scp", "out"], lsp_id: "spice" },
    Language { name: "sql", short_name: "SQL", long_name: "Structured Query Language file", lang_type: LangType::SQL, menu_id: Some("IDM_LANG_SQL"), extensions: &["sql"], lsp_id: "sql" },
    Language { name: "srec", short_name: "S-Record", long_name: "Motorola S-Record binary data", lang_type: LangType::SREC, menu_id: Some("IDM_LANG_SREC"), extensions: &["mot", "srec"], lsp_id: "srec" },
    Language { name: "swift", short_name: "Swift", long_name: "Swift file", lang_type: LangType::SWIFT, menu_id: Some("IDM_LANG_SWIFT"), extensions: &["swift"], lsp_id: "swift" },
    Language { name: "tcl", short_name: "TCL", long_name: "Tool Command Language file", lang_type: LangType::TCL, menu_id: Some("IDM_LANG_TCL"), extensions: &["tcl", "itcl"], lsp_id: "tcl" },
    Language { name: "tehex", short_name: "Tektronix extended HEX", long_name: "Tektronix extended HEX binary data", lang_type: LangType::TEHEX, menu_id: Some("IDM_LANG_TEHEX"), extensions: &["tek"], lsp_id: "tehex" },
    Language { name: "tex", short_name: "TeX", long_name: "TeX file", lang_type: LangType::TEX, menu_id: Some("IDM_LANG_TEX"), extensions: &["tex"], lsp_id: "tex" },
    Language { name: "toml", short_name: "TOML", long_name: "Tom's Obvious Minimal Language file", lang_type: LangType::TOML, menu_id: Some("IDM_LANG_TOML"), extensions: &["toml"], lsp_id: "toml" },
    Language { name: "vb", short_name: "Visual Basic", long_name: "Visual Basic file", lang_type: LangType::VB, menu_id: Some("IDM_LANG_VB"), extensions: &["vb", "vba", "vbs"], lsp_id: "vb" },
    Language { name: "txt2tags", short_name: "txt2tags", long_name: "txt2tags file", lang_type: LangType::TXT2TAGS, menu_id: Some("IDM_LANG_TXT2TAGS"), extensions: &["t2t"], lsp_id: "txt2tags" },
    Language { name: "typescript", short_name: "TypeScript", long_name: "TypeScript file", lang_type: LangType::TYPESCRIPT, menu_id: Some("IDM_LANG_TYPESCRIPT"), extensions: &["ts", "tsx"], lsp_id: "typescript" },
    Language { name: "verilog", short_name: "Verilog", long_name: "Verilog file", lang_type: LangType::VERILOG, menu_id: Some("IDM_LANG_VERILOG"), extensions: &["v", "sv", "vh", "svh"], lsp_id: "verilog" },
    Language { name: "vhdl", short_name: "VHDL", long_name: "VHSIC Hardware Description Language file", lang_type: LangType::VHDL, menu_id: Some("IDM_LANG_VHDL"), extensions: &["vhd", "vhdl"], lsp_id: "vhdl" },
    Language { name: "visualprolog", short_name: "Visual Prolog", long_name: "Visual Prolog file", lang_type: LangType::VISUALPROLOG, menu_id: Some("IDM_LANG_VISUALPROLOG"), extensions: &["pro", "cl", "i", "pack", "ph"], lsp_id: "prolog" },
    Language { name: "xml", short_name: "XML", long_name: "eXtensible Markup Language file", lang_type: LangType::XML, menu_id: Some("IDM_LANG_XML"), extensions: &["xml", "xaml", "xsl", "xslt", "xsd", "xul", "kml", "svg", "mxml", "xsml", "wsdl", "xlf", "xliff", "xbl", "sxbl", "sitemap", "gml", "gpx", "plist", "slnx", "targets", "vcproj", "vcxproj", "csproj", "csxproj", "vbproj", "dbproj", "dproj", "uxf", "drawio", "dio", "wxs", "wixproj", "ilproj"], lsp_id: "xml" },
    Language { name: "yaml", short_name: "YAML", long_name: "YAML Ain't Markup Language", lang_type: LangType::YAML, menu_id: Some("IDM_LANG_YAML"), extensions: &["yml", "yaml"], lsp_id: "yaml" },
    // beyond Notepad++: the requests of the HTTP client (crate nex-http)
    Language { name: "http", short_name: "HTTP", long_name: "HTTP requests file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_HTTP"), extensions: &["http", "rest"], lsp_id: "http" },
    // beyond Notepad++: Markdown and the languages that came after its list
    // ([`Language::follows`] has what each is like)
    Language { name: "astro", short_name: "Astro", long_name: "Astro component", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_ASTRO"), extensions: &["astro"], lsp_id: "astro" },
    Language { name: "bicep", short_name: "Bicep", long_name: "Bicep file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_BICEP"), extensions: &["bicep", "bicepparam"], lsp_id: "bicep" },
    Language { name: "clojure", short_name: "Clojure", long_name: "Clojure source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_CLOJURE"), extensions: &["clj", "cljs", "cljc", "edn"], lsp_id: "clojure" },
    Language { name: "dart", short_name: "Dart", long_name: "Dart source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_DART"), extensions: &["dart"], lsp_id: "dart" },
    Language { name: "dockerfile", short_name: "Dockerfile", long_name: "Dockerfile", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_DOCKERFILE"), extensions: &["dockerfile", "containerfile"], lsp_id: "dockerfile" },
    Language { name: "elixir", short_name: "Elixir", long_name: "Elixir source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_ELIXIR"), extensions: &["ex", "exs"], lsp_id: "elixir" },
    Language { name: "elm", short_name: "Elm", long_name: "Elm source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_ELM"), extensions: &["elm"], lsp_id: "elm" },
    Language { name: "fsharp", short_name: "F#", long_name: "F# source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_FSHARP"), extensions: &["fs", "fsi", "fsx", "fsscript"], lsp_id: "fsharp" },
    Language { name: "fish", short_name: "Fish", long_name: "fish shell script", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_FISH"), extensions: &["fish"], lsp_id: "fish" },
    Language { name: "gleam", short_name: "Gleam", long_name: "Gleam source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_GLEAM"), extensions: &["gleam"], lsp_id: "gleam" },
    Language { name: "glsl", short_name: "GLSL", long_name: "OpenGL Shading Language file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_GLSL"), extensions: &["glsl", "vert", "frag", "geom", "tesc", "tese", "comp"], lsp_id: "glsl" },
    Language { name: "graphql", short_name: "GraphQL", long_name: "GraphQL file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_GRAPHQL"), extensions: &["graphql", "gql", "graphqls"], lsp_id: "graphql" },
    Language { name: "groovy", short_name: "Groovy", long_name: "Groovy source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_GROOVY"), extensions: &["groovy", "gradle", "gvy", "gsh"], lsp_id: "groovy" },
    Language { name: "julia", short_name: "Julia", long_name: "Julia source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_JULIA"), extensions: &["jl"], lsp_id: "julia" },
    Language { name: "kotlin", short_name: "Kotlin", long_name: "Kotlin source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_KOTLIN"), extensions: &["kt", "kts", "ktm"], lsp_id: "kotlin" },
    Language { name: "less", short_name: "Less", long_name: "Less style sheet", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_LESS"), extensions: &["less"], lsp_id: "less" },
    Language { name: "markdown", short_name: "Markdown", long_name: "Markdown file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_MARKDOWN"), extensions: &["md", "markdown", "mdown", "mkd", "mkdn", "mdx"], lsp_id: "markdown" },
    Language { name: "nix", short_name: "Nix", long_name: "Nix expression file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_NIX"), extensions: &["nix"], lsp_id: "nix" },
    Language { name: "odin", short_name: "Odin", long_name: "Odin source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_ODIN"), extensions: &["odin"], lsp_id: "odin" },
    Language { name: "prisma", short_name: "Prisma", long_name: "Prisma schema", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_PRISMA"), extensions: &["prisma"], lsp_id: "prisma" },
    Language { name: "proto", short_name: "Protocol Buffers", long_name: "Protocol Buffers file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_PROTO"), extensions: &["proto"], lsp_id: "proto" },
    Language { name: "rst", short_name: "reStructuredText", long_name: "reStructuredText file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_RST"), extensions: &["rst"], lsp_id: "restructuredtext" },
    Language { name: "scala", short_name: "Scala", long_name: "Scala source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_SCALA"), extensions: &["scala", "sc", "sbt"], lsp_id: "scala" },
    Language { name: "scss", short_name: "SCSS", long_name: "Sass style sheet", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_SCSS"), extensions: &["scss"], lsp_id: "scss" },
    Language { name: "solidity", short_name: "Solidity", long_name: "Solidity source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_SOLIDITY"), extensions: &["sol"], lsp_id: "solidity" },
    Language { name: "starlark", short_name: "Starlark", long_name: "Starlark file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_STARLARK"), extensions: &["bzl", "bazel", "star"], lsp_id: "starlark" },
    Language { name: "svelte", short_name: "Svelte", long_name: "Svelte component", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_SVELTE"), extensions: &["svelte"], lsp_id: "svelte" },
    Language { name: "terraform", short_name: "Terraform", long_name: "Terraform and HCL file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_TERRAFORM"), extensions: &["tf", "tfvars", "tofu", "hcl"], lsp_id: "terraform" },
    Language { name: "typst", short_name: "Typst", long_name: "Typst document", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_TYPST"), extensions: &["typ"], lsp_id: "typst" },
    Language { name: "vue", short_name: "Vue", long_name: "Vue component", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_VUE"), extensions: &["vue"], lsp_id: "vue" },
    Language { name: "wgsl", short_name: "WGSL", long_name: "WebGPU Shading Language file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_WGSL"), extensions: &["wgsl"], lsp_id: "wgsl" },
    Language { name: "zig", short_name: "Zig", long_name: "Zig source file", lang_type: LangType::EXTERNAL, menu_id: Some("IDM_LANG_ZIG"), extensions: &["zig", "zon"], lsp_id: "zig" },
    Language { name: "searchResult", short_name: "Internal Search", long_name: "Internal Search", lang_type: LangType::SEARCHRESULT, menu_id: None, extensions: &[], lsp_id: "plaintext" },
];

impl Language {
    /// The Notepad++ language whose folding, pairs and indentation this one
    /// has: its own, or the most alike for a language beyond Notepad++'s.
    pub fn follows(&self) -> LangType {
        match self.name {
            "astro" | "svelte" | "vue" => LangType::HTML,
            "bicep" => LangType::TYPESCRIPT,
            "clojure" => LangType::LISP,
            "dart" | "groovy" | "kotlin" | "prisma" | "proto" | "scala" | "solidity" => {
                LangType::JAVA
            }
            "dockerfile" => LangType::BASH,
            "elixir" | "fish" | "julia" => LangType::GDSCRIPT,
            "elm" => LangType::HASKELL,
            "fsharp" => LangType::NIM,
            "gleam" | "wgsl" | "zig" => LangType::RUST,
            "glsl" => LangType::C,
            "graphql" | "nix" | "terraform" => LangType::R,
            "less" | "scss" => LangType::CSS,
            "markdown" | "rst" | "typst" => LangType::TEXT,
            "odin" => LangType::GOLANG,
            "starlark" => LangType::PYTHON,
            _ => self.lang_type,
        }
    }
}

/// The language that Zed, and so an extension, calls `name` ("Vue.js").
pub fn by_zed_name(name: &str) -> Option<&'static Language> {
    let name = match name.to_ascii_lowercase().as_str() {
        "vue.js" => "vue",
        "proto" | "protobuf" => "proto",
        "hcl" | "terraform vars" => "terraform",
        "docker" | "containerfile" => "dockerfile",
        "shell script" => "bash",
        "csharp" => "cs",
        "ocaml" | "ocaml interface" => "caml",
        "rest" => "rst",
        "wgsl/wesl" => "wgsl",
        _ => name,
    };
    LANGUAGES
        .iter()
        .find(|l| l.short_name.eq_ignore_ascii_case(name) || l.name.eq_ignore_ascii_case(name))
}

/// "Normal text file".
pub fn normal_text() -> &'static Language {
    &LANGUAGES[0]
}

/// Looks a language up by its `langs.xml` name.
pub fn by_name(name: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.name.eq_ignore_ascii_case(name))
}

/// The language selected by a Language menu command (`IDM_LANG_*`).
pub fn by_menu_id(menu_id: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.menu_id == Some(menu_id))
}

/// The language Notepad++ picks for a file: by extension, then by a few
/// well-known file names, then "Normal text file".
pub fn detect(path: &Path) -> &'static Language {
    let file = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // Notepad++ (Buffer::determineLangFromName / FileManager) special names.
    let special = match file.as_str() {
        "makefile" | "gnumakefile" => Some("makefile"),
        "cmakelists.txt" => Some("cmake"),
        "sconstruct" | "sconscript" | "wscript" => Some("python"),
        "rakefile" | "gemfile" | "podfile" | "vagrantfile" => Some("ruby"),
        // and those of the languages beyond Notepad++
        "dockerfile" | "containerfile" => Some("dockerfile"),
        "jenkinsfile" => Some("groovy"),
        "build.bazel" | "workspace" | "workspace.bazel" | "module.bazel" | "tiltfile" => {
            Some("starlark")
        }
        // Dockerfile.dev
        f if f.starts_with("dockerfile.") || f.starts_with("containerfile.") => Some("dockerfile"),
        _ => None,
    };
    if let Some(name) = special.and_then(by_name) {
        return name;
    }
    let ext = match file.rsplit_once('.') {
        Some((_, ext)) => ext,
        // ".bashrc": the whole name after the dot is the extension
        None => return normal_text(),
    };
    LANGUAGES
        .iter()
        .find(|l| l.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        .unwrap_or_else(normal_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_like_notepad_plus_plus() {
        let d = |p: &str| detect(Path::new(p)).name;
        assert_eq!(d("main.rs"), "rust");
        assert_eq!(d("a/b/App.TSX"), "typescript");
        assert_eq!(d("x.h"), "cpp");
        assert_eq!(d("x.c"), "c");
        assert_eq!(d("index.mjs"), "javascript.js");
        assert_eq!(d("doc.tex"), "latex");
        assert_eq!(d("Makefile"), "makefile");
        assert_eq!(d("CMakeLists.txt"), "cmake");
        assert_eq!(d(".bashrc"), "bash");
        assert_eq!(d("notes.txt"), "normal");
        assert_eq!(d("README"), "normal");
        // beyond Notepad++
        assert_eq!(d("README.md"), "markdown");
        assert_eq!(d("App.vue"), "vue");
        assert_eq!(d("Main.kt"), "kotlin");
        assert_eq!(d("Dockerfile"), "dockerfile");
        assert_eq!(d("Dockerfile.dev"), "dockerfile");
        assert_eq!(d("build.gradle.kts"), "kotlin");
        assert_eq!(detect(Path::new("x.py")).long_name, "Python file");
    }

    #[test]
    fn every_menu_language_is_listed() {
        assert_eq!(by_menu_id("IDM_LANG_GOLANG").unwrap().name, "go");
        assert_eq!(by_menu_id("IDM_LANG_TEXT").unwrap().name, "normal");
        assert_eq!(LANGUAGES[0].lang_type, LangType::TEXT);
        assert_eq!(LangType::STTXT as u32, 96);
        // one entry per Notepad++ language that has a menu command
        let menu = LANGUAGES
            .iter()
            .filter(|l| l.menu_id.is_some() && l.lang_type != LangType::EXTERNAL)
            .count();
        assert_eq!(menu, 94); // all but User Defined Language
    }

    #[test]
    fn no_two_languages_claim_the_same() {
        let mut names = std::collections::HashSet::new();
        let mut menu = std::collections::HashSet::new();
        for l in LANGUAGES {
            assert!(names.insert(l.name), "{}", l.name);
            if let Some(id) = l.menu_id {
                assert!(menu.insert(id), "{id}");
            }
        }
        // an extension of a language beyond Notepad++ is not hidden behind
        // one that comes first
        for l in LANGUAGES
            .iter()
            .filter(|l| l.lang_type == LangType::EXTERNAL)
        {
            for e in l.extensions {
                assert_eq!(detect(Path::new(&format!("a.{e}"))).name, l.name, "{e}");
            }
            assert_ne!(
                l.menu_id.is_some() && l.follows() == LangType::EXTERNAL,
                l.name != "http"
            );
        }
    }
}
