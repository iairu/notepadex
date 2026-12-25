//! Completions: the model gets the text before and after the caret and
//! writes what belongs between them.
//!
//! What the model made of a prompt is kept, so the next one, which mostly
//! begins with the same text, only costs what is new. That also holds for
//! a request that was given up because of further typing.
//!
//! A model reads whole words, or large parts of them, and is lost after
//! half a one ("split_" is not how it would begin "split_whitespace"). So
//! the word at the caret is not part of the prompt: the model writes it
//! again, with tokens that agree with what is typed.

use crate::models::ModelInfo;
use rten::{Dimension, Model, NodeId, Value, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::path::Path;
use std::time::{Duration, Instant};
use tokenizers::Tokenizer;

/// The tokens read at once. Between two of these a request can be given up.
const STEP: usize = 64;

/// What is asked for.
#[derive(Debug, Clone)]
pub struct Request {
    /// The text before the caret. It should begin at the same place while
    /// the user types on: see the head of this file.
    pub prefix: String,
    pub suffix: String,
    pub max_lines: usize,
    pub max_tokens: usize,
    /// Once the first word is there, the time for the rest.
    pub time: Duration,
}

/// One layer's memory of the text so far: its input, and the output that
/// is its next value.
struct Cache {
    input: NodeId,
    output: NodeId,
    heads: usize,
    size: usize,
    /// None once it was handed over to a run that failed.
    value: Option<Value>,
}

impl Cache {
    fn empty(&self) -> Value {
        NdTensor::<f32, 4>::zeros([1, self.heads, 0, self.size]).into()
    }
}

pub struct Completer {
    model: Model,
    words: Tokenizer,
    /// The text of each token that is not special.
    texts: Vec<String>,
    tokens_in: NodeId,
    mask_in: NodeId,
    positions_in: Option<NodeId>,
    logits_out: NodeId,
    caches: Vec<Cache>,
    /// The tokens the caches hold.
    seen: Vec<u32>,
    before: u32,
    after: u32,
    middle: u32,
    /// This token and those above it end a text.
    first_special: u32,
}

impl Completer {
    /// From the folder of the models.
    pub fn load(info: &ModelInfo, models: &Path) -> Result<Completer, String> {
        let (model, tokenizer) = info.files_in(models)?;
        let words = crate::words(&tokenizer)?;
        let model = Model::load_file(&model).map_err(|e| format!("{}: {e}", model.display()))?;
        let node = |name: &str| model.node_id(name).map_err(|e| e.to_string());
        let mut caches = Vec::new();
        for id in model.input_ids() {
            let Some(info) = model.node_info(*id) else {
                continue;
            };
            let Some(rest) = info.name().and_then(|n| n.strip_prefix("past_key_values.")) else {
                continue;
            };
            let shape = info.shape().unwrap_or_default();
            let [_, Dimension::Fixed(heads), _, Dimension::Fixed(size)] = shape[..] else {
                return Err("the model's cache has no fixed size".into());
            };
            caches.push(Cache {
                input: *id,
                output: node(&format!("present.{rest}"))?,
                heads,
                size,
                value: None,
            });
        }
        let first_special = crate::special(&words, "<|endoftext|>")?;
        let texts = (0..first_special)
            .map(|t| words.decode(&[t], false).unwrap_or_default())
            .collect();
        Ok(Completer {
            texts,
            tokens_in: node("input_ids")?,
            mask_in: node("attention_mask")?,
            positions_in: model.node_id("position_ids").ok(),
            logits_out: node("logits")?,
            caches,
            seen: Vec::new(),
            before: crate::special(&words, "<|fim_prefix|>")?,
            after: crate::special(&words, "<|fim_suffix|>")?,
            middle: crate::special(&words, "<|fim_middle|>")?,
            first_special,
            words,
            model,
        })
    }

    /// Forgets everything after the first `n` tokens.
    fn keep(&mut self, n: usize) -> Result<(), String> {
        let n = match self.caches.iter().all(|c| c.value.is_some()) {
            true => n.min(self.seen.len()),
            false => 0,
        };
        if n > 0 && n == self.seen.len() {
            return Ok(());
        }
        for c in &mut self.caches {
            let value = match c.value.take() {
                Some(v) if n > 0 => {
                    let v: NdTensor<f32, 4> =
                        v.try_into().map_err(|_| "the model's cache is damaged")?;
                    v.slice((.., .., ..n, ..)).to_tensor().into()
                }
                _ => c.empty(),
            };
            c.value = Some(value);
        }
        self.seen.truncate(n);
        Ok(())
    }

    /// Reads `tokens` after what was seen. Gives how likely each token is to
    /// follow, when `next`.
    fn read(&mut self, tokens: &[u32], next: bool) -> Result<Vec<f32>, String> {
        let (past, n) = (self.seen.len(), tokens.len());
        let row = |v: Vec<i32>| NdTensor::from_data([1, v.len()], v);
        let mut inputs: Vec<(NodeId, ValueOrView)> = vec![
            (
                self.tokens_in,
                row(tokens.iter().map(|t| *t as i32).collect()).into(),
            ),
            (self.mask_in, row(vec![1; past + n]).into()),
        ];
        if let Some(id) = self.positions_in {
            let positions = (past as i32..(past + n) as i32).collect();
            inputs.push((id, row(positions).into()));
        }
        // handed over, so that they can grow in place
        for c in &mut self.caches {
            let value = c.value.take().ok_or("the model's cache is damaged")?;
            inputs.push((c.input, value.into()));
        }
        let mut wanted: Vec<NodeId> = self.caches.iter().map(|c| c.output).collect();
        if next {
            // a score for every word there is: only when it is needed
            wanted.push(self.logits_out);
        }
        let mut out = self
            .model
            .run(inputs, &wanted, None)
            .map_err(|e| e.to_string())?;
        let scores = if next { out.pop() } else { None };
        for (c, v) in self.caches.iter_mut().zip(out) {
            c.value = Some(v);
        }
        self.seen.extend(tokens);
        let Some(scores) = scores else {
            return Ok(Vec::new());
        };
        let scores: NdTensor<f32, 3> = scores
            .try_into()
            .map_err(|_| "the model's answer has no scores")?;
        Ok(scores.slice((0, scores.size(1) - 1)).to_vec())
    }

    /// The likeliest token; while some of the word at the caret is `left`,
    /// of those that go on with it.
    fn best(&self, scores: &[f32], left: &str) -> Option<u32> {
        let agrees = |i: usize| {
            left.is_empty()
                || self.texts.get(i).is_some_and(|t| {
                    !t.is_empty() && (left.starts_with(t.as_str()) || t.starts_with(left))
                })
        };
        (scores.iter().enumerate())
            .filter(|(i, _)| agrees(*i))
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i as u32)
    }

    /// The text to put between `prefix` and `suffix`; None when `go_on`
    /// said no, which is asked every few words.
    pub fn complete(
        &mut self,
        request: &Request,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Option<String>, String> {
        let (before, word) = request.prefix.split_at(word_at_end(&request.prefix));
        let mut prompt = vec![self.before];
        prompt.extend(crate::ids(&self.words, before)?);
        prompt.push(self.after);
        prompt.extend(crate::ids(&self.words, &request.suffix)?);
        prompt.push(self.middle);
        let last = prompt.len() - 1;
        self.keep(common(&self.seen, &prompt[..last]))?;
        while self.seen.len() < last {
            if !go_on() {
                return Ok(None);
            }
            let to = last.min(self.seen.len() + STEP);
            self.read(&prompt[self.seen.len()..to], false)?;
        }
        let mut token = prompt[last];
        // the word at the caret again
        let mut left = word;
        let mut text = String::new();
        while !left.is_empty() {
            if !go_on() {
                return Ok(None);
            }
            let scores = self.read(&[token], true)?;
            token = self.best(&scores, left).ok_or("the model gave no answer")?;
            let t = &self.texts[token as usize];
            match left.strip_prefix(t.as_str()) {
                Some(rest) => left = rest,
                None => {
                    text = t[left.len()..].to_string();
                    left = "";
                }
            }
        }
        // and what comes after it
        let rest_of_word = text.clone();
        let mut written: Vec<u32> = Vec::new();
        let began = Instant::now();
        loop {
            if let Some(whole) = done(&text, request) {
                return Ok(Some(whole.to_string()));
            }
            if written.len() >= request.max_tokens || began.elapsed() > request.time {
                text = whole_lines(&text).to_string();
                break;
            }
            if !go_on() {
                return Ok(None);
            }
            let scores = self.read(&[token], true)?;
            token = self.best(&scores, "").ok_or("the model gave no answer")?;
            if token >= self.first_special {
                break;
            }
            written.push(token);
            let more = self.words.decode(&written, true);
            text = rest_of_word.clone() + &more.map_err(|e| e.to_string())?;
        }
        // (half a character)
        Ok(Some(text.trim_end_matches('\u{FFFD}').to_string()))
    }
}

/// Where the word begins that `text` ends in the middle of (with the space
/// before it, which belongs to its token); the end when there is none.
fn word_at_end(text: &str) -> usize {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let before = text.trim_end_matches(word);
    let n = text.len() - before.len();
    if n == 0 || n > 60 {
        return text.len();
    }
    before.len() - usize::from(before.ends_with(' '))
}

/// How many tokens `a` and `b` begin with together.
fn common(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// What to offer of `text` when nothing after it would be: it has its
/// lines, comes to an empty line, or writes again the line that already
/// follows the caret's.
fn done<'a>(text: &'a str, request: &Request) -> Option<&'a str> {
    let (lines, _) = text.rsplit_once('\n')?;
    let begun = !lines.trim().is_empty();
    let last = lines.rsplit('\n').next().unwrap_or_default().trim_end();
    let mut follow = request.suffix.lines().skip(1).map(str::trim_end);
    // (with its indent: "}" of an inner block is another one)
    if lines.contains('\n') && !last.is_empty() && follow.find(|l| !l.is_empty()) == Some(last) {
        return Some(lines.rsplit_once('\n').map_or("", |(before, _)| before));
    }
    let empty = begun && last.is_empty();
    let all = text.matches('\n').count() >= request.max_lines.max(1);
    (empty || all && (begun || request.max_lines <= 1)).then_some(lines)
}

/// `text` cut off in the middle: without its last line, unless it is the
/// only one.
fn whole_lines(text: &str) -> &str {
    match text.rsplit_once('\n') {
        Some((lines, _)) if !lines.trim().is_empty() => lines,
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(suffix: &str, max_lines: usize) -> Request {
        Request {
            prefix: String::new(),
            suffix: suffix.into(),
            max_lines,
            max_tokens: 100,
            time: Duration::from_secs(1),
        }
    }

    #[test]
    fn a_completion_ends_in_time() {
        let r = request("\n\n    x.send()\n", 3);
        for goes_on in [
            "",
            "a, b)",
            "a, b)\n",
            "a, b)\n    x.se",
            "\n",
            "\n    one();\n",
        ] {
            assert_eq!(done(goes_on, &r), None, "{goes_on:?}");
        }
        // what follows is not written again
        assert_eq!(done("a, b)\n    x.send()\n", &r), Some("a, b)"));
        assert_eq!(done("a, b)\n\n", &r), Some("a, b)\n"));
        assert_eq!(done("a\nb\nc\n", &r), Some("a\nb\nc"));
        assert_eq!(done("\n", &request("", 1)), Some(""));
        // the end of an inner block is not that of the outer one
        let r = request("\n    }\n", 8);
        assert_eq!(done("if a {\n            b();\n        }\n", &r), None);
        assert_eq!(done("b();\n    }\n", &r), Some("b();"));
    }

    #[test]
    fn the_word_at_the_caret_is_found() {
        let at = |t: &str| t[word_at_end(t)..].to_string();
        assert_eq!(at("for w in text.split_"), "split_");
        assert_eq!(at("    let x = cou"), " cou");
        assert_eq!(at("\u{e9}1"), "1");
        for none in ["f(", "a ", "", &"a".repeat(100)] {
            assert_eq!(at(none), "");
        }
    }

    #[test]
    fn a_line_cut_off_is_left_out() {
        assert_eq!(whole_lines("one();\ntwo("), "one();");
        assert_eq!(whole_lines("one("), "one(");
        assert_eq!(whole_lines("\n  one("), "\n  one(");
    }

    #[test]
    fn what_is_the_same_is_kept() {
        assert_eq!(common(&[1, 2, 3], &[1, 2, 4, 5]), 2);
        assert_eq!(common(&[], &[1]), 0);
    }
}
