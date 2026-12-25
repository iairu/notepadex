//! The vectors of Search by Meaning: texts that mean the same get vectors
//! that point the same way, in many languages.

use crate::models::SEARCH;
use rten::{Model, NodeId, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::path::Path;
use std::sync::Arc;
use tokenizers::Tokenizer;

/// The most of a text that is read, in tokens: more than a passage has.
const MAX_TOKENS: usize = 1024;

pub struct Embedder {
    model: Model,
    words: Tokenizer,
    begin: u32,
    end: u32,
    tokens_in: NodeId,
    mask_in: NodeId,
    out: NodeId,
    /// For passages: one processor less than there are, so that the window
    /// stays quick while a folder is indexed.
    background: Arc<ThreadPool>,
}

impl Embedder {
    /// From the folder of the models.
    pub fn load(models: &Path) -> Result<Embedder, String> {
        let (model, tokenizer) = SEARCH.files_in(models)?;
        let words = crate::words(&tokenizer)?;
        let model = Model::load_file(&model).map_err(|e| format!("{}: {e}", model.display()))?;
        let node = |name: &str| model.node_id(name).map_err(|e| e.to_string());
        let processors = std::thread::available_parallelism().map_or(2, |n| n.get());
        Ok(Embedder {
            begin: crate::special(&words, "<|startoftext|>")?,
            end: crate::special(&words, "<|return|>")?,
            tokens_in: node("input_ids")?,
            mask_in: node("attention_mask")?,
            out: node("last_hidden_state")?,
            background: Arc::new(ThreadPool::with_num_threads((processors - 1).max(1))),
            words,
            model,
        })
    }

    /// The vector of a text, of length 1. `question`: someone waits for it.
    pub fn embed(&self, text: &str, question: bool) -> Result<Vec<f32>, String> {
        let mut tokens = vec![self.begin];
        tokens.extend(crate::ids(&self.words, text)?);
        tokens.truncate(MAX_TOKENS - 1);
        tokens.push(self.end);
        let n = tokens.len();
        let tokens: Vec<i32> = tokens.into_iter().map(|t| t as i32).collect();
        let inputs = vec![
            (self.tokens_in, NdTensor::from_data([1, n], tokens).into()),
            (
                self.mask_in,
                NdTensor::from_data([1, n], vec![1i32; n]).into(),
            ),
        ];
        let mut options = RunOptions::default();
        if !question {
            options.thread_pool = Some(self.background.clone());
        }
        let mut out = self
            .model
            .run(inputs, &[self.out], Some(options))
            .map_err(|e| e.to_string())?;
        let states: NdTensor<f32, 3> = out
            .pop()
            .ok_or("the model gave no answer")?
            .try_into()
            .map_err(|_| "the model's answer is not a vector")?;
        // the first token's state stands for the text
        let mut v = states.slice((0, 0)).to_vec();
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 0.0 {
            v.iter_mut().for_each(|x| *x /= length);
        }
        Ok(v)
    }
}
