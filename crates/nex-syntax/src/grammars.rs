//! The grammars built into NotepadEX, one for (nearly) every Notepad++
//! language, with their highlight and injection queries.
//!
//! Where zedex has the language built in (`crates/grammars` of
//! iairu/zedex), its queries are used (`queries/<name>/`), so that a file
//! looks as it does in zedex (JavaScript is parsed with the TSX grammar,
//! as there); the other grammars bring their own queries, or those of
//! nvim-treesitter (`queries/{commonlisp,d,gdscript,hcl,matlab,
//! pascal,rst,wgsl}`) where they have none, or ones written for NotepadEX.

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

/// The language of a grammar's crate. Except in the web app its tables are
/// packed ([`crate::packed`]); build.rs reads the names out of this file.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! lang {
    ($krate:ident :: $language:ident) => {
        || crate::packed::language(concat!(stringify!($krate), "::", stringify!($language)))
    };
}
#[cfg(target_arch = "wasm32")]
macro_rules! lang {
    ($krate:ident :: language) => {
        $krate::language
    };
    ($krate:ident :: $language:ident) => {
        || Language::new($krate::$language)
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

/// The grammars that only the desktop build links in (feature `full`).
/// The web app knows them too, but fetches each one when a document first
/// needs it ([`crate::ondemand`]): together they would make the app several
/// times bigger to download. `wasm/build-grammars.mjs` builds them for it,
/// from a list that must match this one (a test checks it).
macro_rules! full_grammars {
    ($($name:literal, $aliases:expr, $language:expr, $highlights:expr, $injections:expr, $lexer:literal, $suffixes:expr;)*) => {
        #[cfg(feature = "full")]
        #[rustfmt::skip]
        static FULL: &[Grammar] = &[$(
            Grammar { name: $name, aliases: $aliases, language: $language, highlights: $highlights, injections: $injections, lexer: $lexer, suffixes: $suffixes },
        )*];
        // In the web app the language and its queries come with the
        // grammar's module, once it is loaded.
        #[cfg(all(not(feature = "full"), target_arch = "wasm32"))]
        #[rustfmt::skip]
        static FULL: &[Grammar] = &[$(
            Grammar { name: $name, aliases: $aliases, language: crate::ondemand::not_loaded, highlights: "", injections: "", lexer: $lexer, suffixes: $suffixes },
        )*];
        /// The names of the grammars of `FULL`.
        #[cfg(test)]
        pub(crate) const FULL_NAMES: &[&str] = &[$($name),*];
    };
}

#[rustfmt::skip]
full_grammars! {
    "ada", &[], lang!(tree_sitter_ada::LANGUAGE), tree_sitter_ada::HIGHLIGHTS_QUERY, "", "ada", &[];
    "asm", &["assembly", "nasm"], lang!(tree_sitter_asm::LANGUAGE), tree_sitter_asm::HIGHLIGHTS_QUERY, "", "asm", &["s"];
    "csharp", &["c#", "cs", "c-sharp", "c_sharp"], lang!(tree_sitter_c_sharp::LANGUAGE), tree_sitter_c_sharp::HIGHLIGHTS_QUERY, "", "cs", &[];
    "commonlisp", &["lisp", "common lisp", "elisp"], lang!(tree_sitter_commonlisp::LANGUAGE_COMMONLISP), zed!("commonlisp", highlights), "", "lisp", &[];
    "d", &["dlang"], lang!(tree_sitter_d::LANGUAGE), zed!("d", highlights), "", "d", &[];
    "dart", &[], lang!(tree_sitter_dart::LANGUAGE), tree_sitter_dart::HIGHLIGHTS_QUERY, "", "java", &["dart"];
    "elixir", &["ex"], lang!(tree_sitter_elixir::LANGUAGE), tree_sitter_elixir::HIGHLIGHTS_QUERY, "", "ruby", &["ex", "exs"];
    "erlang", &["erl"], lang!(tree_sitter_erlang::LANGUAGE), tree_sitter_erlang::HIGHLIGHTS_QUERY, "", "erlang", &[];
    "fortran", &[], lang!(tree_sitter_fortran::LANGUAGE), tree_sitter_fortran::HIGHLIGHTS_QUERY, "", "fortran", &[];
    "gdscript", &["gd"], lang!(tree_sitter_gdscript::LANGUAGE), zed!("gdscript", highlights), "", "gdscript", &[];
    "haskell", &["hs"], lang!(tree_sitter_haskell::LANGUAGE), tree_sitter_haskell::HIGHLIGHTS_QUERY, "", "haskell", &[];
    "matlab", &["octave"], lang!(tree_sitter_matlab::LANGUAGE), zed!("matlab", highlights), "", "matlab", &[];
    "objc", &["objective-c", "objectivec", "objective-cpp"], lang!(tree_sitter_objc::LANGUAGE), tree_sitter_objc::HIGHLIGHTS_QUERY, "", "objc", &[];
    "ocaml", &["caml", "ml"], lang!(tree_sitter_ocaml::LANGUAGE_OCAML), tree_sitter_ocaml::HIGHLIGHTS_QUERY, "", "caml", &[];
    "pascal", &["delphi"], lang!(tree_sitter_pascal::LANGUAGE), zed!("pascal", highlights), "", "pascal", &[];
    "powershell", &["ps1", "pwsh", "posh"], lang!(tree_sitter_powershell::LANGUAGE), tree_sitter_powershell::HIGHLIGHTS_QUERY, "", "powershell", &[];
    "r", &["rlang"], lang!(tree_sitter_r::LANGUAGE), tree_sitter_r::HIGHLIGHTS_QUERY, "", "r", &[];
    "sas", &[], lang!(tree_sitter_sas::LANGUAGE), tree_sitter_sas::HIGHLIGHTS_QUERY, "", "sas", &[];
    "scala", &[], lang!(tree_sitter_scala::LANGUAGE), tree_sitter_scala::HIGHLIGHTS_QUERY, "", "java", &["scala", "sc", "sbt"];
    "scheme", &["racket"], lang!(tree_sitter_scheme::LANGUAGE), tree_sitter_scheme::HIGHLIGHTS_QUERY, "", "scheme", &[];
    "sql", &["mssql", "tsql", "mysql", "postgresql", "sqlite"], lang!(tree_sitter_sequel::LANGUAGE), tree_sitter_sequel::HIGHLIGHTS_QUERY, "", "sql", &[];
    "swift", &[], lang!(tree_sitter_swift::LANGUAGE), tree_sitter_swift::HIGHLIGHTS_QUERY, "", "swift", &[];
    "vhdl", &[], lang!(tree_sitter_vhdl::LANGUAGE), tree_sitter_vhdl::HIGHLIGHTS_QUERY, "", "vhdl", &[];
    "zig", &[], lang!(tree_sitter_zig::LANGUAGE), tree_sitter_zig::HIGHLIGHTS_QUERY, "", "rust", &["zig", "zon"];
    "astro", &[], lang!(tree_sitter_astro_next::LANGUAGE), zed!("astro", highlights), zed!("astro", injections), "html", &[];
    "bicep", &[], lang!(tree_sitter_bicep::LANGUAGE), tree_sitter_bicep::HIGHLIGHTS_QUERY, "", "typescript", &[];
    "clojure", &["clj", "cljs", "edn"], lang!(tree_sitter_clojure_orchard::LANGUAGE), zed!("clojure", highlights), "", "lisp", &[];
    "dockerfile", &["docker", "containerfile"], lang!(tree_sitter_containerfile::LANGUAGE), tree_sitter_containerfile::HIGHLIGHTS_QUERY, zed!("dockerfile", injections), "bash", &[];
    "elm", &[], lang!(tree_sitter_elm::LANGUAGE), tree_sitter_elm::HIGHLIGHTS_QUERY, "", "haskell", &[];
    "fish", &[], lang!(tree_sitter_fish::language), tree_sitter_fish::HIGHLIGHTS_QUERY, "", "bash", &[];
    "fsharp", &["f#", "fs"], lang!(tree_sitter_fsharp::LANGUAGE_FSHARP), tree_sitter_fsharp::HIGHLIGHTS_QUERY, "", "caml", &[];
    "gleam", &[], lang!(tree_sitter_gleam::LANGUAGE), tree_sitter_gleam::HIGHLIGHT_QUERY, "", "rust", &[];
    "glsl", &["vert", "frag"], lang!(tree_sitter_glsl::LANGUAGE_GLSL), tree_sitter_glsl::HIGHLIGHTS_QUERY, "", "cpp", &[];
    "graphql", &["gql"], lang!(tree_sitter_graphql::LANGUAGE), zed!("graphql", highlights), "", "typescript", &[];
    "groovy", &["gradle", "jenkinsfile"], lang!(tree_sitter_groovy::LANGUAGE), zed!("groovy", highlights), "", "java", &[];
    "hcl", &["terraform", "tf", "tofu", "opentofu"], lang!(tree_sitter_hcl::LANGUAGE), zed!("hcl", highlights), "", "rust", &[];
    "julia", &["jl"], lang!(tree_sitter_julia::LANGUAGE), zed!("julia", highlights), "", "python", &[];
    "kotlin", &["kt", "kts"], lang!(tree_sitter_kotlin_ng::LANGUAGE), zed!("kotlin", highlights), "", "java", &[];
    "less", &[], lang!(tree_sitter_less::language), zed!("less", highlights), "", "css", &[];
    "nix", &[], lang!(tree_sitter_nix::LANGUAGE), tree_sitter_nix::HIGHLIGHTS_QUERY, tree_sitter_nix::INJECTIONS_QUERY, "rust", &[];
    "odin", &[], lang!(tree_sitter_odin::LANGUAGE), tree_sitter_odin::HIGHLIGHTS_QUERY, "", "go", &[];
    "prisma", &[], lang!(tree_sitter_prisma::LANGUAGE), tree_sitter_prisma::HIGHLIGHTS_QUERY, "", "typescript", &[];
    "proto", &["protobuf", "proto3", "protocol buffers"], lang!(tree_sitter_proto::LANGUAGE), tree_sitter_proto::HIGHLIGHTS_QUERY, "", "cpp", &[];
    "rst", &["restructuredtext", "rest"], lang!(tree_sitter_rst::LANGUAGE), zed!("rst", highlights), "", "markdown", &[];
    "scss", &["sass"], lang!(tree_sitter_scss::language), zed!("scss", highlights), "", "css", &[];
    "solidity", &["sol"], lang!(tree_sitter_solidity::LANGUAGE), zed!("solidity", highlights), "", "cpp", &[];
    "starlark", &["bazel", "bzl"], lang!(tree_sitter_starlark::LANGUAGE), tree_sitter_starlark::HIGHLIGHTS_QUERY, "", "python", &[];
    "svelte", &[], lang!(tree_sitter_svelte_ng::LANGUAGE), zed!("svelte", highlights), zed!("svelte", injections), "html", &[];
    "typst", &["typ"], lang!(tree_sitter_typst::LANGUAGE), tree_sitter_typst::HIGHLIGHTS_QUERY, tree_sitter_typst::INJECTIONS_QUERY, "markdown", &[];
    "vue", &["vue.js"], lang!(tree_sitter_vue_next::LANGUAGE), zed!("vue", highlights), zed!("vue", injections), "html", &[];
    "wgsl", &[], lang!(tree_sitter_wgsl_bevy::LANGUAGE), zed!("wgsl", highlights), "", "rust", &[];
}

/// Whether the grammar called `name` (its own name, not an alias) is
/// fetched when a document first needs it rather than built in: in the
/// web app, the grammars that only the desktop build links in.
pub fn on_demand(name: &str) -> bool {
    #[cfg(all(not(feature = "full"), target_arch = "wasm32"))]
    {
        FULL.iter().any(|g| g.name == name)
    }
    #[cfg(not(all(not(feature = "full"), target_arch = "wasm32")))]
    {
        let _ = name;
        false
    }
}

/// Every built-in grammar of this build.
pub fn all() -> impl Iterator<Item = &'static Grammar> {
    #[cfg(any(feature = "full", target_arch = "wasm32"))]
    let full = FULL.iter();
    #[cfg(not(any(feature = "full", target_arch = "wasm32")))]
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
        "json" if file_name.is_some_and(holds_comments) => "jsonc",
        "tex" => "latex",
        "mssql" => "sql",
        "registry" => "ini",
        "fortran77" => "fortran",
        "asp" | "jsp" => "html",
        "terraform" => "hcl",
        other => other,
    };
    by_name(name)
}

/// Whether a `.json` file is one of those that may have comments and commas
/// after the last item: the settings of TypeScript, VS Code and zedex.
fn holds_comments(file_name: &str) -> bool {
    let name = file_name.to_ascii_lowercase();
    ["tsconfig", "jsconfig"].iter().any(|n| name.starts_with(n))
        || matches!(
            name.as_str(),
            ".eslintrc.json"
                | "devcontainer.json"
                | "extensions.json"
                | "keybindings.json"
                | "keymap.json"
                | "launch.json"
                | "settings.json"
                | "tasks.json"
        )
}

/// The grammars whose files hold the same code as those of `name`, itself
/// first: a pattern for JavaScript is looked for in TypeScript too.
pub fn family(name: &str) -> Vec<String> {
    let all: &[&str] = match name {
        "javascript" | "tsx" | "typescript" => &["javascript", "tsx", "typescript"],
        "c" | "cpp" => &["c", "cpp"],
        "json" | "jsonc" => &["json", "jsonc"],
        _ => &[],
    };
    let mut out = vec![name.to_string()];
    out.extend(all.iter().filter(|n| **n != name).map(|n| n.to_string()));
    out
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
        "clojure" => q!("clojure"),
        "css" => q!("css"),
        "go" => q!("go"),
        "graphql" => q!("graphql"),
        "hcl" => q!("hcl"),
        "html" => q!("html"),
        "ini" => q!("ini"),
        "java" => q!("java"),
        "javascript" => q!("javascript"),
        "json" => q!("json"),
        "jsonc" => q!("jsonc"),
        "kotlin" => q!("kotlin"),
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
        "typst" => q!("typst"),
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
