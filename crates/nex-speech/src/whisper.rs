//! Whisper, OpenAI's speech recognition model, run on this computer by the
//! rten neural network runtime from the ONNX files of the model.
//!
//! The encoder turns a 30 second window of sound into features; the
//! decoder writes the text token by token, each with the ones before it.
//! The rules around it are those of OpenAI's own code: times come in
//! pairs, a text that repeats itself or that the model is unsure of is
//! tried again less strictly, and windows without speech are skipped.

use crate::mel::{LogMel, FRAMES, WINDOW};
use crate::vocab::Vocab;
use crate::SAMPLE_RATE;
use rten::{Model, NodeId, Value, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use std::path::Path;

/// The most tokens of a window, and of the text before it.
const MAX_TOKENS: usize = 224;
const MAX_PROMPT: usize = 223;
/// A text that packs better than this repeats itself.
const REPEATS: f32 = 2.4;
/// The model is unsure of a text whose tokens are less likely than this.
const UNSURE: f32 = -1.0;
/// Likely no speech at all.
const SILENT: f32 = 0.6;
/// How freely the words are picked: strictly first, then less so.
const TEMPERATURES: [f32; 3] = [0.0, 0.4, 0.8];
/// Seconds between one time token and the next.
const TIME_STEP: f32 = 0.02;
const SAMPLES_PER_TIME: usize = SAMPLE_RATE as usize / 50;

/// What was said between two times (in seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The code of the language spoken; none: the model finds out.
    pub language: Option<String>,
    /// Write English, whatever is spoken.
    pub translate: bool,
    /// Text the speech goes on from, and words that come up in it.
    pub prompt: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcript {
    /// The code of the language.
    pub language: String,
    pub segments: Vec<Segment>,
}

impl Transcript {
    pub fn text(&self) -> String {
        let all: String = self.segments.iter().map(|s| s.text.as_str()).collect();
        all.trim().to_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::Failed(e) => f.write_str(e),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}

/// How far a transcription is: called after every window, and with nothing
/// new while a window is worked on. Returning false cancels.
pub type Progress<'a> = &'a mut dyn FnMut(f32, &[Segment]) -> bool;

/// One layer's input of the decoder and the output that is its next value.
struct Cache {
    input: NodeId,
    output: NodeId,
    /// The features of the sound: the same for the whole window.
    fixed: bool,
}

pub struct Whisper {
    encoder: Model,
    decoder: Model,
    vocab: Vocab,
    mel: LogMel,
    features_in: NodeId,
    features_out: NodeId,
    tokens_in: NodeId,
    encoded_in: NodeId,
    cached_in: NodeId,
    logits_out: NodeId,
    caches: Vec<Cache>,
    /// The shape of an empty cache: heads and the size of one.
    heads: usize,
    head_size: usize,
}

/// A window's text at one temperature.
struct Attempt {
    tokens: Vec<u32>,
    /// The mean log probability of the tokens.
    likely: f32,
    silent: f32,
    repeats: f32,
}

impl Whisper {
    pub fn load(
        encoder: &Path,
        decoder: &Path,
        tokenizer: &Path,
        generation: &Path,
    ) -> Result<Whisper, String> {
        let read =
            |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
        let vocab = Vocab::parse(&read(tokenizer)?, &read(generation)?)?;
        let open = |p: &Path| Model::load_file(p).map_err(|e| format!("{}: {e}", p.display()));
        let encoder = open(encoder)?;
        let decoder = open(decoder)?;
        let node = |m: &Model, name: &str| m.node_id(name).map_err(|e| e.to_string());
        let size = |m: &Model, id: NodeId, axis: usize| -> Option<usize> {
            match m.node_info(id)?.shape()?.get(axis)? {
                rten::Dimension::Fixed(n) => Some(*n),
                _ => None,
            }
        };
        let features_in = node(&encoder, "input_features")?;
        let bands = size(&encoder, features_in, 1).unwrap_or(80);
        let mut caches = Vec::new();
        for id in decoder.input_ids() {
            let info = decoder.node_info(*id);
            let Some(name) = info.and_then(|i| i.name()) else {
                continue;
            };
            if let Some(rest) = name.strip_prefix("past_key_values.") {
                caches.push(Cache {
                    input: *id,
                    output: node(&decoder, &format!("present.{rest}"))?,
                    fixed: rest.contains(".encoder."),
                });
            }
        }
        let shape = |axis| {
            caches
                .first()
                .and_then(|c| size(&decoder, c.input, axis))
                .ok_or("the model's decoder has no cache")
        };
        let (heads, head_size) = (shape(1)?, shape(3)?);
        Ok(Whisper {
            mel: LogMel::new(bands),
            features_in,
            features_out: node(&encoder, "last_hidden_state")?,
            tokens_in: node(&decoder, "input_ids")?,
            encoded_in: node(&decoder, "encoder_hidden_states")?,
            cached_in: node(&decoder, "use_cache_branch")?,
            logits_out: node(&decoder, "logits")?,
            caches,
            heads,
            head_size,
            vocab,
            encoder,
            decoder,
        })
    }

    /// The codes of the languages the model knows.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.vocab.languages.iter().map(|(c, _)| c.as_str())
    }

    /// The features of up to 30 seconds of sound.
    fn encode(&self, samples: &[f32]) -> Result<Value, Error> {
        let mel = self.mel.compute(samples);
        let mel = NdTensor::from_data([1, self.mel.bands(), FRAMES], mel);
        let mut out = self
            .encoder
            .run(
                vec![(self.features_in, mel.into())],
                &[self.features_out],
                None,
            )
            .map_err(failed)?;
        out.pop().ok_or_else(|| failed("the model gave no answer"))
    }

    /// One step of the decoder: the scores of the token after each of
    /// `tokens`, whose number is the row length.
    fn step(
        &self,
        encoded: &Value,
        tokens: &[u32],
        cache: &mut Vec<Value>,
    ) -> Result<NdTensor<f32, 3>, Error> {
        let first = cache.is_empty();
        if first {
            cache.extend(self.caches.iter().map(|_| {
                Value::from(NdTensor::<f32, 4>::zeros([
                    1,
                    self.heads,
                    0,
                    self.head_size,
                ]))
            }));
        }
        let ids: Vec<i32> = tokens.iter().map(|t| *t as i32).collect();
        let ids = NdTensor::from_data([1, ids.len()], ids);
        let mut inputs: Vec<(NodeId, ValueOrView)> = vec![
            (self.tokens_in, ids.into()),
            (self.encoded_in, encoded.into()),
            (
                self.cached_in,
                NdTensor::from_data([1], vec![i32::from(!first)]).into(),
            ),
        ];
        // what grows is handed over, so it can grow in place
        let mut kept: Vec<Option<Value>> = Vec::with_capacity(cache.len());
        for (value, c) in cache.drain(..).zip(&self.caches) {
            if c.fixed {
                kept.push(Some(value));
            } else {
                inputs.push((c.input, value.into()));
                kept.push(None);
            }
        }
        for (value, c) in kept.iter().zip(&self.caches) {
            if let Some(value) = value {
                inputs.push((c.input, value.into()));
            }
        }
        // the features come out of the first step only
        let mut wanted = vec![self.logits_out];
        wanted.extend(
            self.caches
                .iter()
                .filter(|c| first || !c.fixed)
                .map(|c| c.output),
        );
        let mut out = self
            .decoder
            .run(inputs, &wanted, None)
            .map_err(failed)?
            .into_iter();
        let logits = out
            .next()
            .ok_or_else(|| failed("the model gave no answer"))?;
        for (old, c) in kept.into_iter().zip(&self.caches) {
            let value = if first || !c.fixed { out.next() } else { old };
            cache.push(value.ok_or_else(|| failed("the model gave no answer"))?);
        }
        logits.try_into().map_err(failed)
    }

    /// The language spoken in `encoded`.
    fn detect(&self, encoded: &Value) -> Result<u32, Error> {
        let logits = self.step(encoded, &[self.vocab.start], &mut Vec::new())?;
        self.vocab
            .languages
            .iter()
            .map(|(_, id)| *id)
            .max_by(|a, b| {
                let score = |id: u32| logits[[0, 0, id as usize]];
                score(*a).total_cmp(&score(*b))
            })
            .ok_or_else(|| failed("the model knows no languages"))
    }

    fn decode(
        &self,
        encoded: &Value,
        prompt: &[u32],
        temperature: f32,
        random: &mut Random,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Attempt, Error> {
        let v = &self.vocab;
        let mut cache = Vec::new();
        let mut tokens: Vec<u32> = Vec::new();
        let mut sum = 0.0;
        let mut silent = 0.0;
        let mut input = prompt.to_vec();
        loop {
            if !go_on() {
                return Err(Error::Cancelled);
            }
            let logits = self.step(encoded, &input, &mut cache)?;
            if tokens.is_empty() {
                // read where the text starts, before the language
                let at = prompt.iter().position(|t| *t == v.start).unwrap_or(0);
                let row = logits.slice((0, at)).to_vec();
                silent = softmax_of(&row, v.no_speech as usize);
            }
            let mut row = logits.slice((0, input.len() - 1)).to_vec();
            allow(v, &tokens, &mut row);
            let logs = log_softmax(&row);
            let next = if temperature == 0.0 {
                argmax(&logs)
            } else {
                random.pick(&row, temperature)
            };
            sum += logs[next];
            if next as u32 == v.end {
                break;
            }
            tokens.push(next as u32);
            if tokens.len() >= MAX_TOKENS {
                break;
            }
            input = vec![next as u32];
        }
        Ok(Attempt {
            likely: sum / (tokens.len() + 1) as f32,
            repeats: packs(&v.text(&tokens)),
            silent,
            tokens,
        })
    }

    /// The best text of a window: tried strictly first, and less strictly
    /// when it repeats itself or is unlikely.
    fn best(
        &self,
        encoded: &Value,
        prompt: &[u32],
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Attempt, Error> {
        let mut random = Random(0x2545_f491_4f6c_dd1d);
        let mut best: Option<Attempt> = None;
        for t in TEMPERATURES {
            let a = self.decode(encoded, prompt, t, &mut random, go_on)?;
            let silence = a.silent > SILENT && a.likely < UNSURE;
            let good = a.repeats <= REPEATS && a.likely >= UNSURE;
            let better = best.as_ref().is_none_or(|b| {
                (a.repeats <= REPEATS, a.likely) > (b.repeats <= REPEATS, b.likely)
            });
            if better {
                best = Some(a);
            }
            if good || silence {
                break;
            }
        }
        best.ok_or_else(|| failed("no text"))
    }

    /// Writes down `samples` (16 kHz, one channel).
    pub fn transcribe(
        &self,
        samples: &[f32],
        options: &Options,
        progress: Progress,
    ) -> Result<Transcript, Error> {
        let v = &self.vocab;
        let mut out = Transcript::default();
        let mut language = options.language.as_deref().and_then(|c| v.language(c));
        let task = if options.translate {
            v.translate
        } else {
            v.transcribe
        };
        let hint = match options.prompt.trim() {
            "" => Vec::new(),
            p => v.tokens(&format!(" {p}")),
        };
        // the text so far, which the next window goes on from
        let mut before: Vec<u32> = Vec::new();
        let mut at = 0;
        let total = samples.len().max(1) as f32;
        // shorter than a tenth of a second: nothing to hear
        while at + SAMPLE_RATE as usize / 10 <= samples.len() {
            let done = at as f32 / total;
            let mut go_on = || progress(done, &[]);
            if !go_on() {
                return Err(Error::Cancelled);
            }
            let window = &samples[at..samples.len().min(at + WINDOW)];
            let encoded = self.encode(window)?;
            if !go_on() {
                return Err(Error::Cancelled);
            }
            let lang = match language {
                Some(l) => l,
                None => *language.insert(self.detect(&encoded)?),
            };
            let mut prompt = Vec::new();
            if !hint.is_empty() || !before.is_empty() {
                // the hint always, and as much of the text as there is room for
                let hint = &hint[..hint.len().min(MAX_PROMPT / 2)];
                let room = MAX_PROMPT - hint.len();
                prompt.push(v.previous);
                prompt.extend(hint);
                prompt.extend(&before[before.len().saturating_sub(room)..]);
            }
            prompt.extend([v.start, lang, task]);
            let heard = self.best(&encoded, &prompt, &mut go_on)?;
            if heard.silent > SILENT && heard.likely < UNSURE {
                at += WINDOW;
                continue;
            }
            let (mut segments, used) = self.segments(&heard.tokens, window.len());
            let offset = at as f32 / SAMPLE_RATE as f32;
            for s in &mut segments {
                s.start += offset;
                s.end += offset;
            }
            if heard.repeats > REPEATS {
                // stuck even so: do not lead the next window astray
                before.clear();
            } else {
                before.extend(heard.tokens.iter().filter(|t| **t < v.end));
            }
            at += used.max(SAMPLE_RATE as usize / 2);
            let done = (at as f32 / total).min(1.0);
            if !progress(done, &segments) {
                return Err(Error::Cancelled);
            }
            out.segments.append(&mut segments);
        }
        if let Some(id) = language {
            let code = v.languages.iter().find(|(_, i)| *i == id);
            out.language = code.map(|(c, _)| c.clone()).unwrap_or_default();
        }
        Ok(out)
    }

    /// The pieces of a window's tokens between their times, and how many
    /// samples of the window they cover: the next window starts there, so
    /// no word is cut in two.
    fn segments(&self, tokens: &[u32], window: usize) -> (Vec<Segment>, usize) {
        split(&self.vocab, tokens, window)
    }
}

fn split(v: &Vocab, tokens: &[u32], window: usize) -> (Vec<Segment>, usize) {
    let is_time = |t: u32| t >= v.first_time;
    let samples = |t: u32| (t - v.first_time) as usize * SAMPLES_PER_TIME;
    let seconds = |t: u32| (t - v.first_time) as f32 * TIME_STEP;
    let length = window as f32 / SAMPLE_RATE as f32;
    let mut out = Vec::new();
    let mut push = |start: f32, end: f32, tokens: &[u32]| {
        let text = v.text(tokens);
        if !text.trim().is_empty() {
            let end = end.min(length).max(start);
            out.push(Segment { start, end, text });
        }
    };
    let mut start = 0.0;
    let mut from = 0;
    let mut closed = None;
    for (i, t) in tokens.iter().enumerate() {
        if !is_time(*t) {
            continue;
        }
        if i > from {
            push(start, seconds(*t), &tokens[from..i]);
            closed = Some(*t);
        }
        start = seconds(*t);
        from = i + 1;
    }
    // text after the last time goes on to the end of the window
    if from < tokens.len() {
        // unless an earlier piece was closed: the rest is heard again,
        // whole, in the next window
        match closed {
            Some(t) if window >= WINDOW && samples(t) > 0 => return (out, samples(t)),
            _ => push(start, length, &tokens[from..]),
        }
        return (out, window);
    }
    // two times at the end: speech goes on after the second
    let n = tokens.len();
    let used = match closed {
        Some(t) if n >= 2 && is_time(tokens[n - 2]) => samples(t),
        _ => window,
    };
    (out, used.min(window))
}

/// Takes away the scores of the tokens that must not come next.
fn allow(v: &Vocab, tokens: &[u32], row: &mut [f32]) {
    const NO: f32 = f32::NEG_INFINITY;
    let end = v.end as usize;
    let first = v.first_time as usize;
    for t in &v.suppressed {
        if let Some(score) = row.get_mut(*t as usize) {
            *score = NO;
        }
    }
    let Some(last) = tokens.last() else {
        // a time first, within the first second
        row[..first].fill(NO);
        let latest = (first + 51).min(row.len());
        row[latest..].fill(NO);
        return;
    };
    let is_time = |t: u32| t >= v.first_time;
    let before_is_time = tokens.len() < 2 || is_time(tokens[tokens.len() - 2]);
    if is_time(*last) {
        if before_is_time {
            // a piece was opened: text
            row[first..].fill(NO);
        } else {
            // a piece was closed: another opens, or the end
            row[..end].fill(NO);
        }
    }
    // times never go back, and a piece is never empty
    if let Some(t) = tokens.iter().rev().find(|t| is_time(**t)) {
        let same = is_time(*last) && !before_is_time;
        let from = (*t as usize + usize::from(!same)).min(row.len());
        row[first..from].fill(NO);
    }
    if tokens.len() == 1 {
        // no empty text
        row[end] = NO;
        if let Some(s) = v.space {
            row[s as usize] = NO;
        }
    }
    // more likely some time than any one word: a time
    let top = row.iter().copied().fold(NO, f32::max);
    let sum: f32 = row[first..].iter().map(|x| (x - top).exp()).sum();
    let word = row[..first].iter().copied().fold(NO, f32::max);
    if sum > 0.0 && sum.ln() + top > word {
        row[..first].fill(NO);
    }
}

fn log_softmax(row: &[f32]) -> Vec<f32> {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = row.iter().map(|x| (x - top).exp()).sum();
    let log = sum.ln() + top;
    row.iter().map(|x| x - log).collect()
}

fn softmax_of(row: &[f32], index: usize) -> f32 {
    log_softmax(row)
        .get(index)
        .copied()
        .unwrap_or(f32::NEG_INFINITY)
        .exp()
}

fn argmax(row: &[f32]) -> usize {
    let mut best = 0;
    for (i, x) in row.iter().enumerate() {
        if *x > row[best] {
            best = i;
        }
    }
    best
}

/// How many times smaller `text` packs.
fn packs(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(text.as_bytes(), 6);
    text.len() as f32 / packed.len() as f32
}

/// xorshift64*: the same picks each time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick(&mut self, row: &[f32], temperature: f32) -> usize {
        let scaled: Vec<f32> = row.iter().map(|x| x / temperature).collect();
        let logs = log_softmax(&scaled);
        let mut left = self.next();
        for (i, l) in logs.iter().enumerate() {
            left -= l.exp();
            if left < 0.0 {
                return i;
            }
        }
        argmax(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vocab::tests::tiny;

    // of the tiny vocabulary: "ab", " a", and the times
    const AB: u32 = 2;
    const A: u32 = 4;
    fn time(seconds: f32) -> u32 {
        17 + (seconds / TIME_STEP).round() as u32
    }

    #[test]
    fn segments_between_times() {
        let v = tiny();
        let tokens = [time(0.0), AB, time(1.0), time(1.0), A, AB, time(2.5)];
        let (s, used) = split(&v, &tokens, WINDOW);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].start, s[0].end, s[0].text.as_str()), (0.0, 1.0, "ab"));
        assert_eq!(s[1].text, " aab");
        // one time at the end: nothing more is said in the window
        assert_eq!(used, WINDOW);
    }

    #[test]
    fn the_next_window_starts_where_the_speech_goes_on() {
        let v = tiny();
        let tokens = [time(0.0), AB, time(20.0), time(20.0)];
        assert_eq!(split(&v, &tokens, WINDOW).1, 20 * SAMPLE_RATE as usize);
        // a piece cut off by the end of the window is heard again whole
        let tokens = [time(0.0), AB, time(20.0), time(20.0), A];
        let (s, used) = split(&v, &tokens, WINDOW);
        assert_eq!((s.len(), used), (1, 20 * SAMPLE_RATE as usize));
        // ... but not at the end of the sound
        let (s, used) = split(&v, &tokens, WINDOW / 2 * 3 / 2);
        assert_eq!((s.len(), used), (2, WINDOW / 2 * 3 / 2));
    }

    #[test]
    fn text_without_times_is_kept() {
        let v = tiny();
        let (s, used) = split(&v, &[time(0.0), AB, A], 32000);
        assert_eq!(
            s,
            [Segment {
                start: 0.0,
                end: 2.0,
                text: "ab a".into()
            }]
        );
        assert_eq!(used, 32000);
        assert_eq!(split(&v, &[], 32000), (vec![], 32000));
    }

    #[test]
    fn times_come_in_pairs() {
        let v = tiny();
        let n = 17 + 1501;
        let row = |tokens: &[u32]| {
            let mut r = vec![0.0; n];
            // words are far likelier than times
            r[..7].fill(20.0);
            allow(&v, tokens, &mut r);
            r
        };
        let no = f32::NEG_INFINITY;
        // first a time, of the first second
        let r = row(&[]);
        assert!(r[..17].iter().all(|x| *x == no));
        assert!(r[17] == 0.0 && r[17 + 50] == 0.0 && r[17 + 51] == no);
        // then text, not a space or the end; "b" is suppressed
        let r = row(&[time(0.0)]);
        assert!(r[AB as usize] == 20.0 && r[1] == no && r[3] == no && r[7] == no);
        assert!(r[17..].iter().all(|x| *x == no));
        // text, or a later time
        let r = row(&[time(1.0), AB]);
        assert!(r[AB as usize] == 20.0);
        assert!(r[time(1.0) as usize] == no && r[time(1.02) as usize] == 0.0);
        // a closed piece: the next opens at the same time or later, or the end
        let r = row(&[time(1.0), AB, time(2.0)]);
        assert!(r[AB as usize] == no);
        assert!(r[time(1.98) as usize] == no && r[time(2.0) as usize] == 0.0);
    }

    #[test]
    fn many_likely_times_beat_one_word() {
        let v = tiny();
        let mut r = vec![0.0; 17 + 1501];
        r[AB as usize] = 1.0;
        allow(&v, &[time(0.0), A], &mut r);
        assert_eq!(r[AB as usize], f32::NEG_INFINITY);
    }

    #[test]
    fn repeated_text_packs_well() {
        assert!(packs(&"thank you ".repeat(30)) > REPEATS);
        assert!(packs("Ask not what your country can do for you.") < REPEATS);
        assert_eq!(packs(""), 0.0);
    }

    #[test]
    fn picks_by_likelihood() {
        let mut r = Random(1);
        let row = [0.0, 5.0, f32::NEG_INFINITY];
        let picks: Vec<usize> = (0..100).map(|_| r.pick(&row, 0.8)).collect();
        assert!(!picks.contains(&2));
        assert!(picks.iter().filter(|p| **p == 1).count() > 90);
    }
}
