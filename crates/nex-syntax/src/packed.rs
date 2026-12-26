//! The languages of the built-in grammars, whose tables are inflated when a
//! language is first used (see build.rs and crates/nex-tables).

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use tree_sitter::Language;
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

mod made {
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
    let packed = made::GRAMMARS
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
