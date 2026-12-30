//! The languages of the built-in grammars, which are inflated when a language
//! is first used (see build.rs and crates/nex-tables): a WebAssembly module
//! each, or only their tables where they are not sandboxed.

use std::sync::OnceLock;
use tree_sitter::Language;

pub use made::language;

#[cfg(sandboxed_grammars)]
mod made {
    use super::*;
    include!(concat!(env!("OUT_DIR"), "/packed.rs"));

    struct Packed {
        /// As in [`crate::grammars`]: `tree_sitter_rust::LANGUAGE`.
        name: &'static str,
        /// The function that returns the language: `tree_sitter_rust`.
        function: &'static str,
        module: &'static [u8],
        size: usize,
        language: OnceLock<Language>,
    }

    impl Packed {
        fn load(&self) -> Language {
            let (words, _) = nex_tables::unpack(self.module, [self.size]);
            // SAFETY: the bytes of the vector, which is at least that long.
            let module =
                unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), self.size) };
            let name = self.function.trim_start_matches("tree_sitter_");
            crate::parser::load_wasm(name, module).unwrap_or_else(|e| {
                // The system lets no program make code, say. No query fits
                // this stand-in, so the text stays without colours. The
                // code is not run unprotected instead.
                eprintln!("NotepadEX: the grammar {name} does not run: {e}");
                Language::new(tree_sitter_json::LANGUAGE)
            })
        }
    }

    /// The language that [`crate::grammars`] calls `name`. The first call
    /// compiles it: 20 ms for a small one, a second for the biggest.
    pub fn language(name: &str) -> Language {
        let packed = GRAMMARS
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{name} is not among the packed grammars"));
        packed.language.get_or_init(|| packed.load()).clone()
    }
}

#[cfg(not(sandboxed_grammars))]
mod made {
    use super::*;
    use std::cell::Cell;
    use std::ffi::c_void;
    use tree_sitter_language::LanguageFn;

    const TABLES: usize = nex_tables::read::TABLES.len();

    /// What a grammar's C function gets: where each of its tables is.
    type Tables = *const *const c_void;

    struct Packed {
        /// As in [`crate::grammars`]: `tree_sitter_rust::LANGUAGE`.
        name: &'static str,
        /// Puts the tables into the language and returns it.
        function: unsafe extern "C" fn(Tables) -> *const (),
        tables: &'static [u8],
        sizes: [usize; TABLES],
        /// The address of the language, once its tables are there.
        language: OnceLock<usize>,
    }

    mod grammars {
        use super::*;
        include!(concat!(env!("OUT_DIR"), "/packed.rs"));
    }

    impl Packed {
        /// Inflates the tables. They stay for as long as the program runs, as
        /// its other fixed data does.
        fn load(&self) -> usize {
            let (tables, starts) = nex_tables::unpack(self.tables, self.sizes);
            let tables: &'static [u32] = tables.leak();
            let tables = starts.map(|start| tables[start..].as_ptr().cast::<c_void>());
            // SAFETY: the tables that build.rs took out of this function's code.
            // It is called once, before anything has its language.
            unsafe { (self.function)(tables.as_ptr()) as usize }
        }
    }

    /// The language that [`crate::grammars`] calls `name`. The first call takes
    /// some milliseconds for the biggest grammars.
    pub fn language(name: &str) -> Language {
        let packed = grammars::GRAMMARS
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{name} is not among the packed grammars"));
        language_at(*packed.language.get_or_init(|| packed.load()))
    }

    /// The tree-sitter language whose `TSLanguage` is at `pointer`. `Language`
    /// is only made from a function that returns the pointer, so one returns it.
    fn language_at(pointer: usize) -> Language {
        thread_local! {
            static NEXT: Cell<usize> = const { Cell::new(0) };
        }
        unsafe extern "C" fn next() -> *const () {
            NEXT.get() as *const ()
        }
        NEXT.set(pointer);
        // SAFETY: `next` returns a language that lives as long as the program.
        Language::new(unsafe { LanguageFn::from_raw(next) })
    }
}
