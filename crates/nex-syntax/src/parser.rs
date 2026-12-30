//! The parsers of all grammars, and the place where grammars that are
//! WebAssembly run.
//!
//! On the desktop the built-in grammars, and those of extensions, are
//! WebAssembly (build.rs, crate::packed): the C code of a grammar, its lexer
//! and scanner, sees the text through a memory of its own. A file made to
//! take over such code gets nothing but that memory. What stays in
//! NotepadEX's own memory is tree-sitter's library, one for all grammars.
//!
//! A memory with a grammar takes about 15 ms to make, too long for the
//! window to wait for. So [`Parser`]s hand theirs back for the next one, but
//! only for the same grammar: what a file did to one stays there.

use tree_sitter::{Language, Tree};

/// Parsers that are kept for later, of all grammars together and of one.
const KEPT: usize = 12;
const KEPT_OF_ONE: usize = 3;

type Ready = (Language, tree_sitter::Parser);

/// Those nobody uses, the one used last at the end.
#[cfg(not(target_arch = "wasm32"))]
fn idle<R>(f: impl FnOnce(&mut Vec<Ready>) -> R) -> R {
    static IDLE: std::sync::Mutex<Vec<Ready>> = std::sync::Mutex::new(Vec::new());
    f(&mut IDLE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// In a browser a parser stays on the thread it was made on.
#[cfg(target_arch = "wasm32")]
fn idle<R>(f: impl FnOnce(&mut Vec<Ready>) -> R) -> R {
    thread_local! {
        static IDLE: std::cell::RefCell<Vec<Ready>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    IDLE.with(|idle| f(&mut idle.borrow_mut()))
}

fn take(language: &Language) -> Option<Ready> {
    idle(|idle| {
        let at = idle.iter().rposition(|(l, _)| l == language)?;
        Some(idle.remove(at))
    })
}

fn keep(ready: Ready) {
    let gone = idle(|idle| {
        let same = idle.iter().filter(|(l, _)| *l == ready.0).count();
        let gone = if same >= KEPT_OF_ONE {
            idle.iter().position(|(l, _)| *l == ready.0)
        } else {
            (idle.len() >= KEPT).then_some(0)
        };
        let gone = gone.map(|i| idle.remove(i));
        idle.push(ready);
        gone
    });
    // (freeing its memory takes a moment, and nobody has to wait for it)
    drop(gone);
}

/// As `tree_sitter::Parser`, for a grammar of either kind.
#[derive(Default)]
pub struct Parser(Option<Ready>);

impl Parser {
    pub fn new() -> Parser {
        Parser::default()
    }

    /// Sets the grammar. An error: this version of tree-sitter does not
    /// know its format, or its memory could not be made.
    pub fn set_language(&mut self, language: &Language) -> Result<(), String> {
        if self.0.as_ref().is_some_and(|(l, _)| l == language) {
            return Ok(());
        }
        self.hand_back();
        self.0 = Some(match take(language) {
            Some(ready) => ready,
            None => make(language)?,
        });
        Ok(())
    }

    /// Parses `text`. `old` is the tree of the text before, moved along with
    /// the edits. `None` without a grammar, and when its code failed.
    pub fn parse(&mut self, text: impl AsRef<[u8]>, old: Option<&Tree>) -> Option<Tree> {
        let (language, mut parser) = self.0.take()?;
        let tree = parser.parse(text, old);
        self.0 = match &tree {
            Some(_) => Some((language, parser)),
            // who knows what it left in its memory
            None => {
                drop(parser);
                make(&language).ok()
            }
        };
        tree
    }

    fn hand_back(&mut self) {
        if let Some((language, mut parser)) = self.0.take() {
            parser.reset();
            keep((language, parser));
        }
    }
}

impl Drop for Parser {
    fn drop(&mut self) {
        self.hand_back();
    }
}

fn make(language: &Language) -> Result<Ready, String> {
    let mut parser = tree_sitter::Parser::new();
    #[cfg(feature = "wasm-grammars")]
    if language.is_wasm() {
        parser.set_wasm_store(store()?).map_err(|e| e.to_string())?;
    }
    parser.set_language(language).map_err(|e| e.to_string())?;
    Ok((language.clone(), parser))
}

#[cfg(feature = "wasm-grammars")]
fn store() -> Result<tree_sitter::WasmStore, String> {
    static ENGINE: std::sync::OnceLock<tree_sitter::wasmtime::Engine> = std::sync::OnceLock::new();
    let engine = ENGINE.get_or_init(tree_sitter::wasmtime::Engine::default);
    tree_sitter::WasmStore::new(engine).map_err(|e| e.to_string())
}

/// The grammar in the WebAssembly module `wasm`, whose function is called
/// `tree_sitter_<name>`. Compiles it, which takes 20 ms for a small one and
/// a second for the biggest.
#[cfg(feature = "wasm-grammars")]
pub(crate) fn load_wasm(name: &str, wasm: &[u8]) -> Result<Language, String> {
    let mut store = store()?;
    let language = store.load_language(name, wasm).map_err(|e| e.to_string())?;
    // that memory has the grammar already: for who parses with it first
    let mut parser = tree_sitter::Parser::new();
    if parser.set_wasm_store(store).is_ok() && parser.set_language(&language).is_ok() {
        keep((language.clone(), parser));
    }
    Ok(language)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn language(name: &str) -> Language {
        (crate::grammars::by_name(name).unwrap().language)()
    }

    #[test]
    fn parsers_go_from_one_text_to_the_next() {
        let (rust, json) = (language("rust"), language("json"));
        let mut p = Parser::new();
        assert!(p.parse("[1]", None).is_none(), "no grammar yet");
        for _ in 0..3 {
            p.set_language(&rust).unwrap();
            let tree = p.parse("fn a() {}", None).unwrap();
            assert_eq!(tree.root_node().kind(), "source_file");
            assert!(!tree.root_node().has_error());
            p.set_language(&json).unwrap();
            let tree = p.parse("[1, 2]", None).unwrap();
            assert_eq!(tree.root_node().kind(), "document");
            assert!(!tree.root_node().has_error());
        }
    }

    #[test]
    fn few_parsers_are_kept() {
        let json = language("json");
        let many: Vec<Parser> = (0..KEPT_OF_ONE + 3)
            .map(|_| {
                let mut p = Parser::new();
                p.set_language(&json).unwrap();
                p
            })
            .collect();
        drop(many);
        let idle = idle();
        assert!(idle.iter().filter(|(l, _)| *l == json).count() <= KEPT_OF_ONE);
        assert!(idle.len() <= KEPT);
    }

    /// What NotepadEX is released with: no grammar's code runs in its own
    /// memory. (Without clang the build has them there, see build.rs.)
    #[cfg(sandboxed_grammars)]
    #[test]
    fn every_built_in_grammar_is_webassembly() {
        // (the biggest ones take a second each)
        for name in ["c", "html", "json", "markdown", "markdown-inline", "rust"] {
            assert!(language(name).is_wasm(), "{name}");
        }
    }
}
