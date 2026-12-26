//! The engine of NotepadEX's built-in AI: a model that completes code and
//! one that makes the vectors of Search by Meaning, run on this computer by
//! the rten neural network runtime, without Ollama or any other program.
//!
//! Nothing here goes online but [`models::ModelInfo`]'s `download`, which
//! only the user's click on Download calls. Loading a model that is not
//! there is an error.

pub mod complete;
pub mod models;
pub mod search;

use tokenizers::Tokenizer;

/// The words of a model. Text that looks like one of its special tokens,
/// such as `<|fim_prefix|>` in this program's own source, stays text.
fn words(path: &std::path::Path) -> Result<Tokenizer, String> {
    let bad = |e: tokenizers::Error| format!("{}: {e}", path.display());
    let mut t = Tokenizer::from_file(path).map_err(bad)?;
    t.with_padding(None);
    t.with_truncation(None).map_err(bad)?;
    t.set_encode_special_tokens(true);
    Ok(t)
}

fn ids(t: &Tokenizer, text: &str) -> Result<Vec<u32>, String> {
    let e = t.encode_fast(text, false).map_err(|e| e.to_string())?;
    Ok(e.get_ids().to_vec())
}

fn special(t: &Tokenizer, name: &str) -> Result<u32, String> {
    t.token_to_id(name)
        .ok_or_else(|| format!("the model's tokenizer has no {name}"))
}
