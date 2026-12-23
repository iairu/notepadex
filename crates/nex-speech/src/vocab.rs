//! The words of a Whisper model (its tokenizer.json): the text of tokens,
//! and the special ones that steer it.

use serde_json::Value;
use std::collections::HashMap;

pub struct Vocab {
    /// The bytes of each token; the special ones are empty.
    bytes: Vec<Vec<u8>>,
    ids: HashMap<Vec<u8>, u32>,
    longest: usize,
    /// `<|en|>` and so on: the code and its token.
    pub languages: Vec<(String, u32)>,
    pub end: u32,
    pub start: u32,
    pub translate: u32,
    pub transcribe: u32,
    pub previous: u32,
    pub no_speech: u32,
    pub no_timestamps: u32,
    /// `<|0.00|>`; the ones after it go up in steps of 0.02 seconds.
    pub first_time: u32,
    /// Tokens never written: symbols that are not speech, and the special
    /// tokens.
    pub suppressed: Vec<u32>,
    /// The token of a single space, which no text starts with.
    pub space: Option<u32>,
}

/// GPT-2 writes each byte as a character that can be printed; this is the
/// way back.
fn unprintable() -> HashMap<char, u8> {
    let plain = |b: u8| matches!(b, 0x21..=0x7e | 0xa1..=0xac | 0xae..=0xff);
    let mut next = 256u32;
    (0..=255u8)
        .map(|b| {
            let c = if plain(b) {
                b as char
            } else {
                next += 1;
                char::from_u32(next - 1).unwrap_or(' ')
            };
            (c, b)
        })
        .collect()
}

impl Vocab {
    /// From the texts of `tokenizer.json` and `generation_config.json`.
    pub fn parse(tokenizer: &str, generation: &str) -> Result<Vocab, String> {
        let bad = |what: &str| format!("the model's tokenizer has no {what}");
        let t: Value = serde_json::from_str(tokenizer).map_err(|e| e.to_string())?;
        let g: Value = serde_json::from_str(generation).map_err(|e| e.to_string())?;
        let words = t["model"]["vocab"].as_object().ok_or(bad("vocabulary"))?;
        let added = t["added_tokens"].as_array().ok_or(bad("special tokens"))?;
        let special: HashMap<&str, u32> = added
            .iter()
            .filter_map(|a| Some((a["content"].as_str()?, a["id"].as_u64()? as u32)))
            .collect();
        let back = unprintable();
        let mut bytes: Vec<Vec<u8>> = Vec::new();
        let mut ids = HashMap::new();
        for (word, id) in words {
            let id = id.as_u64().unwrap_or(0) as usize;
            if id > 1_000_000 {
                return Err(bad("vocabulary"));
            }
            if special.contains_key(word.as_str()) {
                continue;
            }
            let raw: Vec<u8> = word.chars().filter_map(|c| back.get(&c).copied()).collect();
            if bytes.len() <= id {
                bytes.resize(id + 1, Vec::new());
            }
            ids.insert(raw.clone(), id as u32);
            bytes[id] = raw;
        }
        let token = |name: &str| special.get(name).copied().ok_or_else(|| bad(name));
        let start = token("<|startoftranscript|>")?;
        let translate = token("<|translate|>")?;
        // the languages stand between the start and "translate"
        let mut languages: Vec<(String, u32)> = special
            .iter()
            .filter(|(_, id)| (start + 1..translate).contains(id))
            .map(|(name, id)| (name.trim_matches(['<', '|', '>']).to_string(), *id))
            .collect();
        languages.sort_by_key(|(_, id)| *id);
        let mut suppressed: Vec<u32> = g["suppress_tokens"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| Some(v.as_u64()? as u32)).collect())
            .unwrap_or_default();
        let no_timestamps = token("<|notimestamps|>")?;
        let end = token("<|endoftext|>")?;
        suppressed.extend(end + 1..=no_timestamps);
        suppressed.sort_unstable();
        suppressed.dedup();
        Ok(Vocab {
            longest: bytes.iter().map(Vec::len).max().unwrap_or(1),
            space: ids.get(b" ".as_slice()).copied(),
            bytes,
            ids,
            languages,
            end,
            start,
            translate,
            transcribe: token("<|transcribe|>")?,
            previous: token("<|startofprev|>")?,
            no_speech: token("<|nospeech|>").or_else(|_| token("<|nocaptions|>"))?,
            no_timestamps,
            first_time: no_timestamps + 1,
            suppressed,
        })
    }

    pub fn language(&self, code: &str) -> Option<u32> {
        self.languages
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, id)| *id)
    }

    /// The text of `tokens`, without the special ones and the times.
    pub fn text(&self, tokens: &[u32]) -> String {
        let bytes: Vec<u8> = tokens
            .iter()
            .filter(|t| **t < self.end)
            .filter_map(|t| self.bytes.get(*t as usize))
            .flatten()
            .copied()
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The tokens of `text`, the longest that fits at each place. That is
    /// not always how the model would split it, which is good enough for
    /// the text it is only told to have heard before.
    pub fn tokens(&self, text: &str) -> Vec<u32> {
        let mut rest = text.as_bytes();
        let mut out = Vec::new();
        while !rest.is_empty() {
            let longest = self.longest.min(rest.len());
            let found = (1..=longest)
                .rev()
                .find_map(|n| self.ids.get(&rest[..n]).map(|id| (n, *id)));
            let n = match found {
                Some((n, id)) => {
                    out.push(id);
                    n
                }
                None => 1,
            };
            rest = &rest[n..];
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn tiny() -> Vocab {
        let tokenizer = r#"{"model":{"vocab":{"a":0,"b":1,"ab":2,"Ġ":3,"Ġa":4,"Ã":5,"©":6}},
            "added_tokens":[
            {"id":7,"content":"<|endoftext|>"},{"id":8,"content":"<|startoftranscript|>"},
            {"id":9,"content":"<|en|>"},{"id":10,"content":"<|sk|>"},
            {"id":11,"content":"<|translate|>"},{"id":12,"content":"<|transcribe|>"},
            {"id":13,"content":"<|startoflm|>"},{"id":14,"content":"<|startofprev|>"},
            {"id":15,"content":"<|nocaptions|>"},{"id":16,"content":"<|notimestamps|>"},
            {"id":17,"content":"<|0.00|>"}]}"#;
        Vocab::parse(tokenizer, r#"{"suppress_tokens":[1,8]}"#).unwrap()
    }

    #[test]
    fn reads_a_tokenizer() {
        let v = tiny();
        assert_eq!(v.languages, [("en".into(), 9), ("sk".into(), 10)]);
        assert_eq!(v.language("sk"), Some(10));
        assert_eq!(v.language("xx"), None);
        assert_eq!((v.end, v.start, v.no_speech, v.first_time), (7, 8, 15, 17));
        assert_eq!(v.suppressed, [1, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(v.space, Some(3));
    }

    #[test]
    fn text_and_back() {
        let v = tiny();
        assert_eq!(v.text(&[8, 9, 2, 4, 5, 6, 17]), "ab aé");
        assert_eq!(v.tokens("ab aé"), [2, 4, 5, 6]);
        // what no token has is left out
        assert_eq!(v.tokens("azb"), [0, 1]);
    }

    #[test]
    fn a_broken_file_is_an_error() {
        assert!(Vocab::parse("{}", "{}").is_err());
        assert!(Vocab::parse("not json", "{}").is_err());
    }
}
