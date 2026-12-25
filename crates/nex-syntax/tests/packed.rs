//! The packed tables of the grammars against those that the C compiler
//! makes of the same code, in the crates of the grammars.
// Not on macOS, whose linker refuses to have the scanners twice (build.rs).
#![cfg(all(feature = "full", not(target_os = "macos")))]

use std::ffi::{c_char, c_void};
use tree_sitter::Language;

/// The start of `TSLanguage` (`parser.h` of tree-sitter).
#[repr(C)]
struct Raw {
    abi_version: u32,
    symbol_count: u32,
    alias_count: u32,
    token_count: u32,
    external_token_count: u32,
    state_count: u32,
    large_state_count: u32,
    production_id_count: u32,
    field_count: u32,
    max_alias_sequence_length: u16,
    parse_table: *const u16,
    small_parse_table: *const u16,
    small_parse_table_map: *const u32,
    parse_actions: *const c_void,
    symbol_names: *const *const c_char,
    field_names: *const *const c_char,
    field_map_slices: *const c_void,
    field_map_entries: *const c_void,
    symbol_metadata: *const c_void,
    public_symbol_map: *const u16,
    alias_map: *const u16,
    alias_sequences: *const u16,
    lex_modes: *const u16,
    lex_fn: *const c_void,
    keyword_lex_fn: *const c_void,
    keyword_capture_token: u16,
    external_scanner: [*const c_void; 7],
    primary_state_ids: *const u16,
}

/// What the tables of a language say: for each state the number of its
/// actions for each symbol, and the rest of the tables.
struct Tables {
    counts: [u32; 9],
    parse: Vec<u16>,
    small: Vec<u16>,
    small_map: Vec<u32>,
    lex_modes: Vec<u16>,
    primary: Vec<u16>,
}

fn tables(language: Language) -> Tables {
    let pointer = language.into_raw().cast::<Raw>();
    // SAFETY: a language that is part of the program, with tables as big as
    // its counts say.
    unsafe {
        let raw = &*pointer;
        let states = raw.state_count as usize;
        let large = raw.large_state_count as usize;
        let slice = |p: *const u16, n: usize| match n {
            0 => Vec::new(),
            _ => std::slice::from_raw_parts(p, n).to_vec(),
        };
        let small_map = match states - large {
            0 => Vec::new(),
            n => std::slice::from_raw_parts(raw.small_parse_table_map, n).to_vec(),
        };
        // each small state: how many groups, then for each its action, how
        // many symbols, and those
        let mut small = Vec::new();
        for start in &small_map {
            let mut at = raw.small_parse_table.add(*start as usize);
            let groups = *at;
            small.push(groups);
            at = at.add(1);
            for _ in 0..groups {
                let n = 2 + *at.add(1) as usize;
                small.extend(slice(at, n));
                at = at.add(n);
            }
        }
        Tables {
            counts: [
                raw.abi_version,
                raw.symbol_count,
                raw.alias_count,
                raw.token_count,
                raw.external_token_count,
                raw.state_count,
                raw.large_state_count,
                raw.production_id_count,
                raw.field_count,
            ],
            parse: slice(raw.parse_table, large * raw.symbol_count as usize),
            small,
            small_map,
            lex_modes: slice(
                raw.lex_modes,
                states * if raw.abi_version >= 15 { 3 } else { 2 },
            ),
            primary: match raw.abi_version {
                ..14 => Vec::new(),
                _ => slice(raw.primary_state_ids, states),
            },
        }
    }
}

macro_rules! compiled {
    ($($name:literal $language:expr),* $(,)?) => {
        /// The grammars by the names of `nex_syntax::grammars`, from their
        /// crates.
        fn compiled() -> Vec<(&'static str, Language)> {
            vec![$(($name, Language::from($language))),*]
        }
    };
}

compiled! {
    "bash" tree_sitter_bash::LANGUAGE,
    "batch" tree_sitter_batch::LANGUAGE,
    "c" tree_sitter_c::LANGUAGE,
    "cmake" tree_sitter_cmake::LANGUAGE,
    "cpp" tree_sitter_cpp::LANGUAGE,
    "css" tree_sitter_css::LANGUAGE,
    "diff" tree_sitter_diff::LANGUAGE,
    "go" tree_sitter_go::LANGUAGE,
    "html" tree_sitter_html::LANGUAGE,
    "ini" tree_sitter_ini::LANGUAGE,
    "java" tree_sitter_java::LANGUAGE,
    "javascript" tree_sitter_typescript::LANGUAGE_TSX,
    "jsdoc" tree_sitter_jsdoc::LANGUAGE,
    "json" tree_sitter_json::LANGUAGE,
    "jsonc" tree_sitter_json::LANGUAGE,
    "lua" tree_sitter_lua::LANGUAGE,
    "make" tree_sitter_make::LANGUAGE,
    "markdown" tree_sitter_md::LANGUAGE,
    "markdown-inline" tree_sitter_md::INLINE_LANGUAGE,
    "php" tree_sitter_php::LANGUAGE_PHP,
    "php_only" tree_sitter_php::LANGUAGE_PHP_ONLY,
    "properties" tree_sitter_properties::LANGUAGE,
    "python" tree_sitter_python::LANGUAGE,
    "regex" tree_sitter_regex::LANGUAGE,
    "ruby" tree_sitter_ruby::LANGUAGE,
    "rust" tree_sitter_rust::LANGUAGE,
    "toml" tree_sitter_toml_ng::LANGUAGE,
    "tsx" tree_sitter_typescript::LANGUAGE_TSX,
    "typescript" tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
    "xml" tree_sitter_xml::LANGUAGE_XML,
    "yaml" tree_sitter_yaml::LANGUAGE,
    "ada" tree_sitter_ada::LANGUAGE,
    "asm" tree_sitter_asm::LANGUAGE,
    "csharp" tree_sitter_c_sharp::LANGUAGE,
    "commonlisp" tree_sitter_commonlisp::LANGUAGE_COMMONLISP,
    "d" tree_sitter_d::LANGUAGE,
    "dart" tree_sitter_dart::LANGUAGE,
    "elixir" tree_sitter_elixir::LANGUAGE,
    "erlang" tree_sitter_erlang::LANGUAGE,
    "fortran" tree_sitter_fortran::LANGUAGE,
    "gdscript" tree_sitter_gdscript::LANGUAGE,
    "haskell" tree_sitter_haskell::LANGUAGE,
    "matlab" tree_sitter_matlab::LANGUAGE,
    "objc" tree_sitter_objc::LANGUAGE,
    "ocaml" tree_sitter_ocaml::LANGUAGE_OCAML,
    "pascal" tree_sitter_pascal::LANGUAGE,
    "powershell" tree_sitter_powershell::LANGUAGE,
    "r" tree_sitter_r::LANGUAGE,
    "sas" tree_sitter_sas::LANGUAGE,
    "scala" tree_sitter_scala::LANGUAGE,
    "scheme" tree_sitter_scheme::LANGUAGE,
    "sql" tree_sitter_sequel::LANGUAGE,
    "swift" tree_sitter_swift::LANGUAGE,
    "vhdl" tree_sitter_vhdl::LANGUAGE,
    "zig" tree_sitter_zig::LANGUAGE,
    "astro" tree_sitter_astro_next::LANGUAGE,
    "bicep" tree_sitter_bicep::LANGUAGE,
    "clojure" tree_sitter_clojure_orchard::LANGUAGE,
    "dockerfile" tree_sitter_containerfile::LANGUAGE,
    "elm" tree_sitter_elm::LANGUAGE,
    "fish" tree_sitter_fish::language(),
    "fsharp" tree_sitter_fsharp::LANGUAGE_FSHARP,
    "gleam" tree_sitter_gleam::LANGUAGE,
    "glsl" tree_sitter_glsl::LANGUAGE_GLSL,
    "graphql" tree_sitter_graphql::LANGUAGE,
    "groovy" tree_sitter_groovy::LANGUAGE,
    "hcl" tree_sitter_hcl::LANGUAGE,
    "julia" tree_sitter_julia::LANGUAGE,
    "kotlin" tree_sitter_kotlin_ng::LANGUAGE,
    "less" tree_sitter_less::language(),
    "nix" tree_sitter_nix::LANGUAGE,
    "odin" tree_sitter_odin::LANGUAGE,
    "prisma" tree_sitter_prisma::LANGUAGE,
    "proto" tree_sitter_proto::LANGUAGE,
    "rst" tree_sitter_rst::LANGUAGE,
    "scss" tree_sitter_scss::language(),
    "solidity" tree_sitter_solidity::LANGUAGE,
    "starlark" tree_sitter_starlark::LANGUAGE,
    "svelte" tree_sitter_svelte_ng::LANGUAGE,
    "typst" tree_sitter_typst::LANGUAGE,
    "vue" tree_sitter_vue_next::LANGUAGE,
    "wgsl" tree_sitter_wgsl_bevy::LANGUAGE,
}

#[test]
fn packed_tables_are_those_of_the_c_compiler() {
    let mut compiled = compiled();
    for grammar in nex_syntax::grammars::all() {
        let name = grammar.name;
        let at = compiled.iter().position(|c| c.0 == name);
        let at = at.unwrap_or_else(|| panic!("add {name} to this test"));
        let expected = tables(compiled.swap_remove(at).1);
        let packed = tables((grammar.language)());
        // not assert_eq: the tables are long
        assert!(packed.counts == expected.counts, "{name}: counts");
        assert!(packed.parse == expected.parse, "{name}: parse table");
        assert!(packed.small_map == expected.small_map, "{name}: small map");
        assert!(packed.small == expected.small, "{name}: small states");
        assert!(packed.lex_modes == expected.lex_modes, "{name}: lex modes");
        assert!(packed.primary == expected.primary, "{name}: primary states");
    }
    assert!(compiled.is_empty(), "grammars that are not built in");
}
