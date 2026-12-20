//! The REPL of NotepadEX, as in Zed: code runs in a kernel and its output
//! shows under the code.
//!
//! * [`cells`]: a document's cells, split at `# %%` lines (the "percent"
//!   format of Jupytext, VS Code, Spyder and Zed).
//! * [`notebook`]: Jupyter notebooks (`.ipynb`, nbformat 4) as such a
//!   document, and back, keeping their outputs and metadata.
//! * [`output`]: what a kernel shows: streams, results, pictures, errors.
//! * [`kernelspec`], [`kernel`]: the kernels of the installed Jupyter
//!   kernelspecs, run over Jupyter's messaging protocol (ZeroMQ, spoken
//!   by [`zmtp`] without a native library), and a built-in REPL for
//!   Python and Node.js when no Jupyter kernel is installed (desktop
//!   only).

pub mod cells;
pub mod notebook;
pub mod output;

#[cfg(not(target_arch = "wasm32"))]
mod jupyter;
#[cfg(not(target_arch = "wasm32"))]
pub mod kernel;
#[cfg(not(target_arch = "wasm32"))]
pub mod kernelspec;
#[cfg(not(target_arch = "wasm32"))]
mod repl;
#[cfg(not(target_arch = "wasm32"))]
pub mod zmtp;

pub use cells::{Cell, CellKind};
pub use notebook::Notebook;
pub use output::Output;
