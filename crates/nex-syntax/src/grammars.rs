//! The grammars built into NotepadEX, one for (nearly) every Notepad++
//! language, with their highlight and injection queries.
//!
//! Where zedex has the language built in (`crates/grammars` of
//! iairu/zedex), its queries are used (`queries/<name>/`), so that a file
//! looks as it does in zedex (JavaScript is parsed with the TSX grammar,
//! as there); the other grammars bring their own queries, or those of
//! nvim-treesitter (`queries/{commonlisp,d,gdscript,matlab,pascal}`)
//! where they have none.

use nex_core::Language as NppLanguage;
use tree_sitter::Language;

/// A built-in grammar.
pub struct Grammar {
    /// The name the grammar goes by (`rust`, `cpp`, `markdown-inline`).
    pub name: &'static str,
    /// Other names a document or an injection may call it by (`c++`,
    /// `js`, `shell`), lower case.
    pub aliases: &'static [&'static str],
    pub language: fn() -> Language,
    pub highlights: &'static str,
    pub injections: &'static str,
    /// The Notepad++ language (`LexerType` of `stylers.xml`) whose colours
    /// it is drawn with in the Notepad++ themes.
    pub lexer: &'static str,
    /// File name endings that Notepad++ has no language for but this
    /// grammar has (`md`, `dart`).
    pub suffixes: &'static [&'static str],
}

macro_rules! zed {
    ($name:literal, highlights) => {
        include_str!(concat!("../queries/", $name, "/highlights.scm"))
    };
    ($name:literal, injections) => {
        include_str!(concat!("../queries/", $name, "/injections.scm"))
    };
}

macro_rules! lang {
    ($e:expr) => {
        || Language::new($e)
    };
}

/// The grammars of every build, the web app's included.
#[rustfmt::skip]
static CORE: &[Grammar] = &[
    Grammar { name: "bash", aliases: &["sh", "shell", "shellscript", "zsh"], language: lang!(tree_sitter_bash::LANGUAGE), highlights: zed!("bash", highlights), injections: zed!("bash", injections), lexer: "bash", suffixes: &["zsh"] },
    Grammar { name: "batch", aliases: &["bat", "cmd"], language: lang!(tree_sitter_batch::LANGUAGE), highlights: tree_sitter_batch::HIGHLIGHTS_QUERY, injections: "", lexer: "batch", suffixes: &[] },
    Grammar { name: "c", aliases: &[], language: lang!(tree_sitter_c::LANGUAGE), highlights: zed!("c", highlights), injections: zed!("c", injections), lexer: "c", suffixes: &[] },
    Grammar { name: "cmake", aliases: &[], language: lang!(tree_sitter_cmake::LANGUAGE), highlights: tree_sitter_cmake::HIGHLIGHTS_QUERY, injections: "", lexer: "cmake", suffixes: &[] },
    Grammar { name: "cpp", aliases: &["c++", "cxx"], language: lang!(tree_sitter_cpp::LANGUAGE), highlights: zed!("cpp", highlights), injections: zed!("cpp", injections), lexer: "cpp", suffixes: &[] },
    Grammar { name: "css", aliases: &[], language: lang!(tree_sitter_css::LANGUAGE), highlights: zed!("css", highlights), injections: zed!("css", injections), lexer: "css", suffixes: &[] },
    Grammar { name: "diff", aliases: &["patch"], language: lang!(tree_sitter_diff::LANGUAGE), highlights: zed!("diff", highlights), injections: "", lexer: "diff", suffixes: &[] },
    Grammar { name: "go", aliases: &["golang"], language: lang!(tree_sitter_go::LANGUAGE), highlights: zed!("go", highlights), injections: zed!("go", injections), lexer: "go", suffixes: &[] },
    Grammar { name: "html", aliases: &["htm", "xhtml"], language: lang!(tree_sitter_html::LANGUAGE), highlights: zed!("html", highlights), injections: zed!("html", injections), lexer: "html", suffixes: &[] },
    Grammar { name: "ini", aliases: &["dosini", "registry"], language: lang!(tree_sitter_ini::LANGUAGE), highlights: tree_sitter_ini::HIGHLIGHTS_QUERY, injections: "", lexer: "ini", suffixes: &[] },
    Grammar { name: "java", aliases: &[], language: lang!(tree_sitter_java::LANGUAGE), highlights: tree_sitter_java::HIGHLIGHTS_QUERY, injections: "", lexer: "java", suffixes: &[] },
    Grammar { name: "javascript", aliases: &["js", "jsx", "ecmascript", "node", "actionscript"], language: lang!(tree_sitter_typescript::LANGUAGE_TSX), highlights: zed!("javascript", highlights), injections: zed!("javascript", injections), lexer: "javascript.js", suffixes: &["cjs"] },
    Grammar { name: "jsdoc", aliases: &[], language: lang!(tree_sitter_jsdoc::LANGUAGE), highlights: zed!("jsdoc", highlights), injections: "", lexer: "javascript.js", suffixes: &[] },
    Grammar { name: "json", aliases: &["geojson"], language: lang!(tree_sitter_json::LANGUAGE), highlights: zed!("json", highlights), injections: "", lexer: "json", suffixes: &[] },
    Grammar { name: "jsonc", aliases: &["json5", "json with comments"], language: lang!(tree_sitter_json::LANGUAGE), highlights: zed!("jsonc", highlights), injections: "", lexer: "json", suffixes: &["jsonc"] },
    Grammar { name: "lua", aliases: &[], language: lang!(tree_sitter_lua::LANGUAGE), highlights: tree_sitter_lua::HIGHLIGHTS_QUERY, injections: "", lexer: "lua", suffixes: &[] },
    Grammar { name: "make", aliases: &["makefile", "mk"], language: lang!(tree_sitter_make::LANGUAGE), highlights: tree_sitter_make::HIGHLIGHTS_QUERY, injections: "", lexer: "makefile", suffixes: &[] },
    Grammar { name: "markdown", aliases: &["md"], language: lang!(tree_sitter_md::LANGUAGE), highlights: zed!("markdown", highlights), injections: zed!("markdown", injections), lexer: "markdown", suffixes: &["md", "markdown", "mdx", "mkd"] },
    Grammar { name: "markdown-inline", aliases: &["markdown_inline"], language: lang!(tree_sitter_md::INLINE_LANGUAGE), highlights: zed!("markdown-inline", highlights), injections: zed!("markdown-inline", injections), lexer: "markdown", suffixes: &[] },
    Grammar { name: "php", aliases: &[], language: lang!(tree_sitter_php::LANGUAGE_PHP), highlights: tree_sitter_php::HIGHLIGHTS_QUERY, injections: tree_sitter_php::INJECTIONS_QUERY, lexer: "php", suffixes: &[] },
    Grammar { name: "php_only", aliases: &["php-only"], language: lang!(tree_sitter_php::LANGUAGE_PHP_ONLY), highlights: tree_sitter_php::HIGHLIGHTS_QUERY, injections: "", lexer: "php", suffixes: &[] },
    Grammar { name: "properties", aliases: &["props", "java-properties"], language: lang!(tree_sitter_properties::LANGUAGE), highlights: tree_sitter_properties::HIGHLIGHTS_QUERY, injections: "", lexer: "props", suffixes: &[] },
    Grammar { name: "python", aliases: &["py", "python3"], language: lang!(tree_sitter_python::LANGUAGE), highlights: zed!("python", highlights), injections: zed!("python", injections), lexer: "python", suffixes: &[] },
    Grammar { name: "regex", aliases: &["regexp"], language: lang!(tree_sitter_regex::LANGUAGE), highlights: zed!("regex", highlights), injections: "", lexer: "javascript.js", suffixes: &[] },
    Grammar { name: "ruby", aliases: &["rb"], language: lang!(tree_sitter_ruby::LANGUAGE), highlights: tree_sitter_ruby::HIGHLIGHTS_QUERY, injections: "", lexer: "ruby", suffixes: &[] },
    Grammar { name: "rust", aliases: &["rs"], language: lang!(tree_sitter_rust::LANGUAGE), highlights: zed!("rust", highlights), injections: zed!("rust", injections), lexer: "rust", suffixes: &[] },
    Grammar { name: "toml", aliases: &[], language: lang!(tree_sitter_toml_ng::LANGUAGE), highlights: tree_sitter_toml_ng::HIGHLIGHTS_QUERY, injections: "", lexer: "toml", suffixes: &[] },
    Grammar { name: "tsx", aliases: &["typescriptreact"], language: lang!(tree_sitter_typescript::LANGUAGE_TSX), highlights: zed!("tsx", highlights), injections: zed!("tsx", injections), lexer: "typescript", suffixes: &["tsx"] },
    Grammar { name: "typescript", aliases: &["ts"], language: lang!(tree_sitter_typescript::LANGUAGE_TYPESCRIPT), highlights: zed!("typescript", highlights), injections: zed!("typescript", injections), lexer: "typescript", suffixes: &["mts", "cts"] },
    Grammar { name: "xml", aliases: &["svg", "xsl", "plist"], language: lang!(tree_sitter_xml::LANGUAGE_XML), highlights: tree_sitter_xml::XML_HIGHLIGHT_QUERY, injections: "", lexer: "xml", suffixes: &[] },
    Grammar { name: "yaml", aliases: &["yml"], language: lang!(tree_sitter_yaml::LANGUAGE), highlights: zed!("yaml", highlights), injections: zed!("yaml", injections), lexer: "yaml", suffixes: &[] },
];

/// The grammars of the desktop build (feature `full`): the web app leaves
/// them out to stay small to download.
#[cfg(feature = "full")]
#[rustfmt::skip]
static FULL: &[Grammar] = &[
    Grammar { name: "ada", aliases: &[], language: lang!(tree_sitter_ada::LANGUAGE), highlights: tree_sitter_ada::HIGHLIGHTS_QUERY, injections: "", lexer: "ada", suffixes: &[] },
    Grammar { name: "asm", aliases: &["assembly", "nasm"], language: lang!(tree_sitter_asm::LANGUAGE), highlights: tree_sitter_asm::HIGHLIGHTS_QUERY, injections: "", lexer: "asm", suffixes: &["s"] },
    Grammar { name: "csharp", aliases: &["c#", "cs", "c-sharp", "c_sharp"], language: lang!(tree_sitter_c_sharp::LANGUAGE), highlights: tree_sitter_c_sharp::HIGHLIGHTS_QUERY, injections: "", lexer: "cs", suffixes: &[] },
    Grammar { name: "commonlisp", aliases: &["lisp", "common lisp", "elisp"], language: lang!(tree_sitter_commonlisp::LANGUAGE_COMMONLISP), highlights: zed!("commonlisp", highlights), injections: "", lexer: "lisp", suffixes: &[] },
    Grammar { name: "d", aliases: &["dlang"], language: lang!(tree_sitter_d::LANGUAGE), highlights: zed!("d", highlights), injections: "", lexer: "d", suffixes: &[] },
    Grammar { name: "dart", aliases: &[], language: lang!(tree_sitter_dart::LANGUAGE), highlights: tree_sitter_dart::HIGHLIGHTS_QUERY, injections: "", lexer: "java", suffixes: &["dart"] },
    Grammar { name: "elixir", aliases: &["ex"], language: lang!(tree_sitter_elixir::LANGUAGE), highlights: tree_sitter_elixir::HIGHLIGHTS_QUERY, injections: "", lexer: "ruby", suffixes: &["ex", "exs"] },
    Grammar { name: "erlang", aliases: &["erl"], language: lang!(tree_sitter_erlang::LANGUAGE), highlights: tree_sitter_erlang::HIGHLIGHTS_QUERY, injections: "", lexer: "erlang", suffixes: &[] },
    Grammar { name: "fortran", aliases: &[], language: lang!(tree_sitter_fortran::LANGUAGE), highlights: tree_sitter_fortran::HIGHLIGHTS_QUERY, injections: "", lexer: "fortran", suffixes: &[] },
    Grammar { name: "gdscript", aliases: &["gd"], language: lang!(tree_sitter_gdscript::LANGUAGE), highlights: zed!("gdscript", highlights), injections: "", lexer: "gdscript", suffixes: &[] },
    Grammar { name: "haskell", aliases: &["hs"], language: lang!(tree_sitter_haskell::LANGUAGE), highlights: tree_sitter_haskell::HIGHLIGHTS_QUERY, injections: "", lexer: "haskell", suffixes: &[] },
    Grammar { name: "matlab", aliases: &["octave"], language: lang!(tree_sitter_matlab::LANGUAGE), highlights: zed!("matlab", highlights), injections: "", lexer: "matlab", suffixes: &[] },
    Grammar { name: "objc", aliases: &["objective-c", "objectivec", "objective-cpp"], language: lang!(tree_sitter_objc::LANGUAGE), highlights: tree_sitter_objc::HIGHLIGHTS_QUERY, injections: "", lexer: "objc", suffixes: &[] },
    Grammar { name: "ocaml", aliases: &["caml", "ml"], language: lang!(tree_sitter_ocaml::LANGUAGE_OCAML), highlights: tree_sitter_ocaml::HIGHLIGHTS_QUERY, injections: "", lexer: "caml", suffixes: &[] },
    Grammar { name: "pascal", aliases: &["delphi"], language: lang!(tree_sitter_pascal::LANGUAGE), highlights: zed!("pascal", highlights), injections: "", lexer: "pascal", suffixes: &[] },
    Grammar { name: "powershell", aliases: &["ps1", "pwsh", "posh"], language: lang!(tree_sitter_powershell::LANGUAGE), highlights: tree_sitter_powershell::HIGHLIGHTS_QUERY, injections: "", lexer: "powershell", suffixes: &[] },
    Grammar { name: "r", aliases: &["rlang"], language: lang!(tree_sitter_r::LANGUAGE), highlights: tree_sitter_r::HIGHLIGHTS_QUERY, injections: "", lexer: "r", suffixes: &[] },
    Grammar { name: "sas", aliases: &[], language: lang!(tree_sitter_sas::LANGUAGE), highlights: tree_sitter_sas::HIGHLIGHTS_QUERY, injections: "", lexer: "sas", suffixes: &[] },
    Grammar { name: "scala", aliases: &[], language: lang!(tree_sitter_scala::LANGUAGE), highlights: tree_sitter_scala::HIGHLIGHTS_QUERY, injections: "", lexer: "java", suffixes: &["scala", "sc", "sbt"] },
    Grammar { name: "scheme", aliases: &["racket"], language: lang!(tree_sitter_scheme::LANGUAGE), highlights: tree_sitter_scheme::HIGHLIGHTS_QUERY, injections: "", lexer: "scheme", suffixes: &[] },
    Grammar { name: "sql", aliases: &["mssql", "tsql", "mysql", "postgresql", "sqlite"], language: lang!(tree_sitter_sequel::LANGUAGE), highlights: tree_sitter_sequel::HIGHLIGHTS_QUERY, injections: "", lexer: "sql", suffixes: &[] },
    Grammar { name: "swift", aliases: &[], language: lang!(tree_sitter_swift::LANGUAGE), highlights: tree_sitter_swift::HIGHLIGHTS_QUERY, injections: "", lexer: "swift", suffixes: &[] },
    Grammar { name: "vhdl", aliases: &[], language: lang!(tree_sitter_vhdl::LANGUAGE), highlights: tree_sitter_vhdl::HIGHLIGHTS_QUERY, injections: "", lexer: "vhdl", suffixes: &[] },
    Grammar { name: "zig", aliases: &[], language: lang!(tree_sitter_zig::LANGUAGE), highlights: tree_sitter_zig::HIGHLIGHTS_QUERY, injections: "", lexer: "rust", suffixes: &["zig", "zon"] },
];

/// Every built-in grammar of this build.
pub fn all() -> impl Iterator<Item = &'static Grammar> {
    #[cfg(feature = "full")]
    let full = FULL.iter();
    #[cfg(not(feature = "full"))]
    let full = [].iter();
    CORE.iter().chain(full)
}

/// The built-in grammar called `name` (or one of its aliases), ignoring
/// case.
pub fn by_name(name: &str) -> Option<&'static Grammar> {
    let name = name.trim().to_ascii_lowercase();
    all()
        .find(|g| g.name == name)
        .or_else(|| all().find(|g| g.aliases.contains(&name.as_str())))
}

/// The grammar a Notepad++ language is highlighted with. `file_name`
/// tells TypeScript from TSX.
pub fn for_npp_language(lang: &NppLanguage, file_name: Option<&str>) -> Option<&'static Grammar> {
    let name = match lang.name {
        "normal" | "searchResult" | "nfo" => return file_name.and_then(for_file_name),
        "typescript" if file_name.is_some_and(|f| f.to_ascii_lowercase().ends_with(".tsx")) => {
            "tsx"
        }
        "javascript.js" | "javascript" | "actionscript" => "javascript",
        "cs" => "csharp",
        "lisp" => "commonlisp",
        "caml" => "ocaml",
        "makefile" => "make",
        "props" => "properties",
        "json5" => "jsonc",
        "tex" => "latex",
        "mssql" => "sql",
        "registry" => "ini",
        "fortran77" => "fortran",
        "asp" | "jsp" => "html",
        other => other,
    };
    by_name(name)
}

/// A grammar for a file that Notepad++ has no language for, by its name
/// (`README.md`).
pub fn for_file_name(file_name: &str) -> Option<&'static Grammar> {
    let lower = file_name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.')?.1;
    all().find(|g| g.suffixes.contains(&ext))
}

/// The outline query of a built-in grammar (`outline.scm`, in the format
/// of zedex's): what the breadcrumbs and the Function List show. zedex's
/// own where it has one, else one written for NotepadEX in its format.
pub fn outline_query(grammar_name: &str) -> Option<&'static str> {
    macro_rules! q {
        ($name:literal) => {
            include_str!(concat!("../queries/", $name, "/outline.scm"))
        };
    }
    Some(match grammar_name {
        "bash" => q!("bash"),
        "c" => q!("c"),
        "cpp" => q!("cpp"),
        "csharp" => q!("csharp"),
        "css" => q!("css"),
        "go" => q!("go"),
        "html" => q!("html"),
        "ini" => q!("ini"),
        "java" => q!("java"),
        "javascript" => q!("javascript"),
        "json" => q!("json"),
        "jsonc" => q!("jsonc"),
        "lua" => q!("lua"),
        "make" => q!("make"),
        "markdown" => q!("markdown"),
        "php" | "php_only" => q!("php"),
        "powershell" => q!("powershell"),
        "python" => q!("python"),
        "ruby" => q!("ruby"),
        "rust" => q!("rust"),
        "scala" => q!("scala"),
        "swift" => q!("swift"),
        "toml" => q!("toml"),
        "tsx" => q!("tsx"),
        "typescript" => q!("typescript"),
        "xml" => q!("xml"),
        "yaml" => q!("yaml"),
        "zig" => q!("zig"),
        _ => return None,
    })
}

/// The runnables query of a built-in grammar (`runnables.scm`, zedex's):
/// where tasks can run from (tests, `main`, scripts).
pub fn runnables_query(grammar_name: &str) -> Option<&'static str> {
    macro_rules! q {
        ($name:literal) => {
            include_str!(concat!("../queries/", $name, "/runnables.scm"))
        };
    }
    Some(match grammar_name {
        "bash" => q!("bash"),
        "c" => q!("c"),
        "cpp" => q!("cpp"),
        "go" => q!("go"),
        "javascript" => q!("javascript"),
        "json" => q!("json"),
        "python" => q!("python"),
        "rust" => q!("rust"),
        "tsx" => q!("tsx"),
        "typescript" => q!("typescript"),
        _ => return None,
    })
}
