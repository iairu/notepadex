//! Syntax highlighting of NotepadEX with tree-sitter, as in zedex.
//!
//! * [`grammars`]: the grammars built in, one for nearly every Notepad++
//!   language, with zedex's queries where zedex has the language;
//! * [`Registry`]: those and the grammars and queries of installed zedex
//!   extensions, compiled on first use;
//! * [`DocSyntax`]: one document's syntax tree, parsed again only where the
//!   text changed, and the highlights of the part on screen, injected
//!   languages included (the JavaScript of an HTML page, the code blocks of
//!   Markdown);
//! * [`structural`]: code found and replaced by its syntax, with patterns
//!   as ast-grep's;
//! * [`StyleSheet`]: the colours of the Notepad++ Style Configurator
//!   (`stylers.xml` and its themes), for when no extension theme is chosen.
//!
//! Highlights come as style keys: a capture name of the queries
//! (`keyword.control`) and the Notepad++ language whose colours it takes.
//! The editor turns them into colours with the extension theme's
//! `syntax_color` or with [`StyleSheet::style_for`].

pub mod errors;
pub mod grammars;
pub mod lexers;
pub mod npp_style;
#[cfg(all(target_arch = "wasm32", not(feature = "full")))]
pub mod ondemand;
pub mod outline;
mod outlined;
#[cfg(not(target_arch = "wasm32"))]
mod packed;
mod parser;
pub mod registry;
pub mod runnables;
pub mod sections;
pub mod structural;
pub mod syntax;
pub mod testcases;

pub use errors::{ErrorKind, SyntaxError, Trust};
pub use npp_style::{Style, StyleSheet};
pub use outline::{symbols_containing, OutlineConfig, OutlineItem};
pub use outlined::Outlined;
pub use parser::Parser;
pub use registry::{ExtensionLanguage, HighlightConfig, Loading, Registry};
pub use runnables::{Runnable, RunnablesConfig};
pub use syntax::{drop_behind, DocSyntax, Items, Span, LONG};
#[cfg(not(target_arch = "wasm32"))]
pub use syntax::{Highlights, SHORT};
pub use tree_sitter::{InputEdit, Point};

#[cfg(test)]
mod tests;
