//! The index of one folder: for every passage the vector an embedding
//! model gave it and its words, but not its text, which is read from the
//! file when it is shown. Kept in one file in the settings folder of this
//! computer.
//!
//! A search ranks the passages twice, by the angle between the vectors
//! (meaning) and by how many of the question's words they have (BM25), and
//! adds the two: a name such as `parse_line` is found by its words, "where
//! are lines read" by its meaning, because few passages have most of the
//! words of a sentence.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

const MAGIC: &[u8; 8] = b"NEXSEM01";
/// The passages of one file that a search gives at most.
const PER_FILE: usize = 3;
/// The passages nearest to the question that count.
const DEPTH: usize = 200;
/// What the words count for beside the meaning.
const WORDS_WEIGHT: f32 = 0.6;

/// A vector in 8 bits a number, a quarter of the size.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vector {
    v: Vec<i8>,
    /// Its length, to divide by.
    norm: f32,
}

impl Vector {
    pub fn new(from: &[f32]) -> Vector {
        let max = from.iter().fold(0f32, |m, x| m.max(x.abs()));
        let scale = if max > 0.0 { 127.0 / max } else { 0.0 };
        Vector::raw(from.iter().map(|x| (x * scale).round() as i8).collect())
    }

    fn raw(v: Vec<i8>) -> Vector {
        let sum: i64 = v.iter().map(|&x| x as i64 * x as i64).sum();
        Vector {
            norm: (sum as f32).sqrt(),
            v,
        }
    }

    pub fn len(&self) -> usize {
        self.v.len()
    }

    /// The cosine of the angle between two vectors: 1 for the same
    /// direction.
    pub fn cosine(&self, other: &Vector) -> f32 {
        if self.v.len() != other.v.len() || self.norm == 0.0 || other.norm == 0.0 {
            return 0.0;
        }
        let dot: i32 = self
            .v
            .iter()
            .zip(&other.v)
            .map(|(&a, &b)| a as i32 * b as i32)
            .sum();
        dot as f32 / (self.norm * other.norm)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Passage {
    pub start: u32,
    pub end: u32,
    pub title: String,
    /// Of the text the model read: the same text is not sent again.
    pub hash: u64,
    /// Its words (hashed) and how often each comes.
    pub words: Vec<(u32, u8)>,
    pub vector: Vector,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct File {
    pub size: u64,
    /// Nanoseconds since 1970.
    pub modified: u64,
    pub passages: Vec<Passage>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    /// The model the vectors are from: another one's cannot be compared.
    pub model: String,
    /// By the path from the folder, with `/`.
    pub files: BTreeMap<String, File>,
}

/// The first 8 bytes of the SHA-256.
pub fn hash(text: &str) -> u64 {
    use sha2::Digest;
    let d = sha2::Sha256::digest(text.as_bytes());
    u64::from_le_bytes(d[..8].try_into().unwrap_or_default())
}

fn word_hash(w: &str) -> u32 {
    // FNV-1a: small, and the same in every build
    w.bytes()
        .fold(0x811c_9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// The words of a text in lower case without accents; a name such as
/// `parseHttpLine` or `parse_http_line` gives its parts and itself.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |w: &str| {
        let w: String = w
            .nfd()
            .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .collect();
        if w.chars().count() > 1 || !w.is_ascii() {
            out.push(w);
        }
    };
    for name in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let mut parts = 0;
        for part in name.split('_').filter(|p| !p.is_empty()) {
            let chars: Vec<(usize, char)> = part.char_indices().collect();
            let mut from = 0;
            for i in 1..chars.len() {
                let (at, c) = chars[i];
                let before = chars[i - 1].1;
                let next_lower = chars.get(i + 1).is_some_and(|n| n.1.is_lowercase());
                // fooBar, HTTPServer
                if c.is_uppercase()
                    && (before.is_lowercase() || before.is_uppercase() && next_lower)
                {
                    push(&part[from..at]);
                    from = at;
                    parts += 1;
                }
            }
            push(&part[from..]);
            parts += 1;
        }
        if parts > 1 {
            push(name);
        }
    }
    out
}

/// The words of a text, hashed and counted.
pub fn count_words(text: &str) -> Vec<(u32, u8)> {
    let mut n: BTreeMap<u32, u8> = BTreeMap::new();
    for w in words(text) {
        let c = n.entry(word_hash(&w)).or_default();
        *c = c.saturating_add(1);
    }
    n.into_iter().collect()
}

/// A passage found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Which of the indexes searched.
    pub index: usize,
    pub rel: String,
    pub start: usize,
    pub end: usize,
    pub title: String,
    pub score: f32,
}

/// The passages of `indexes` that answer the question best. Without its
/// `vector` they are ranked by their words alone. `wanted` chooses the
/// files.
pub fn search(
    indexes: &[&Index],
    question: &str,
    vector: Option<&Vector>,
    wanted: &dyn Fn(usize, &str) -> bool,
    most: usize,
) -> Vec<Found> {
    let mut all: Vec<(usize, &str, &Passage)> = Vec::new();
    for (i, index) in indexes.iter().enumerate() {
        for (rel, f) in &index.files {
            if wanted(i, rel) {
                all.extend(f.passages.iter().map(|p| (i, rel.as_str(), p)));
            }
        }
    }
    let mut score = vec![0f32; all.len()];
    if let Some(q) = vector {
        let mut list: Vec<(f32, usize)> = all
            .iter()
            .enumerate()
            .map(|(i, (_, _, p))| (q.cosine(&p.vector), i))
            .collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0));
        list.truncate(DEPTH);
        // models differ in what cosine a good answer has: from the last to
        // the first of the list is 0 to 1
        let (best, worst) = match (list.first(), list.last()) {
            (Some(a), Some(b)) => (a.0, b.0),
            _ => (0.0, 0.0),
        };
        let span = (best - worst).max(0.05);
        for (c, i) in list {
            if c > 0.0 {
                score[i] = ((c - worst) / span).max(0.001);
            }
        }
    }
    for (s, i) in by_words(question, &all) {
        score[i] += WORDS_WEIGHT * s;
    }

    let mut order: Vec<usize> = (0..all.len()).filter(|&i| score[i] > 0.0).collect();
    order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));
    let mut of_file: HashMap<(usize, &str), usize> = HashMap::new();
    let mut out = Vec::new();
    for i in order {
        let (index, rel, p) = all[i];
        let n = of_file.entry((index, rel)).or_default();
        if *n == PER_FILE {
            continue;
        }
        *n += 1;
        out.push(Found {
            index,
            rel: rel.to_string(),
            start: p.start as usize,
            end: p.end as usize,
            title: p.title.clone(),
            score: score[i],
        });
        if out.len() == most {
            break;
        }
    }
    out
}

/// BM25 of the passages that have a word of the question, as a part (0 to 1)
/// of what a passage full of all the words would get.
fn by_words(question: &str, all: &[(usize, &str, &Passage)]) -> Vec<(f32, usize)> {
    let asked: HashSet<u32> = words(question).iter().map(|w| word_hash(w)).collect();
    if asked.is_empty() || all.is_empty() {
        return Vec::new();
    }
    let length = |p: &Passage| p.words.iter().map(|w| w.1 as f32).sum::<f32>();
    let mean = (all.iter().map(|a| length(a.2)).sum::<f32>() / all.len() as f32).max(1.0);
    // word -> the passages it is in
    let mut found: HashMap<u32, Vec<(usize, u8)>> = HashMap::new();
    for (i, (_, _, p)) in all.iter().enumerate() {
        for w in &asked {
            if let Ok(k) = p.words.binary_search_by_key(w, |x| x.0) {
                found.entry(*w).or_default().push((i, p.words[k].1));
            }
        }
    }
    let total = all.len() as f32;
    // a word in many passages ("the") says little, a rare one much
    let idf = |n: f32| (1.0 + (total - n + 0.5) / (n + 0.5)).ln();
    let most: f32 = asked
        .iter()
        .map(|w| 2.2 * idf(found.get(w).map_or(0, Vec::len) as f32))
        .sum();
    let mut score: HashMap<usize, f32> = HashMap::new();
    for list in found.values() {
        let idf = idf(list.len() as f32);
        for (i, count) in list {
            let tf = *count as f32;
            let k = 1.2 * (0.25 + 0.75 * length(all[*i].2) / mean);
            *score.entry(*i).or_default() += idf * tf * 2.2 / (tf + k) / most;
        }
    }
    score.into_iter().map(|(i, s)| (s, i)).collect()
}

impl Index {
    pub fn passages(&self) -> usize {
        self.files.values().map(|f| f.passages.len()).sum()
    }

    /// The numbers of the vectors, 0 while there are none.
    pub fn dims(&self) -> usize {
        self.files
            .values()
            .flat_map(|f| &f.passages)
            .map(|p| p.vector.len())
            .next()
            .unwrap_or(0)
    }

    fn to_bytes(&self) -> Vec<u8> {
        fn text(out: &mut Vec<u8>, s: &str) {
            out.extend((s.len() as u32).to_le_bytes());
            out.extend(s.as_bytes());
        }
        let mut out = MAGIC.to_vec();
        text(&mut out, &self.model);
        out.extend((self.dims() as u32).to_le_bytes());
        out.extend((self.files.len() as u32).to_le_bytes());
        for (rel, f) in &self.files {
            text(&mut out, rel);
            out.extend(f.size.to_le_bytes());
            out.extend(f.modified.to_le_bytes());
            out.extend((f.passages.len() as u32).to_le_bytes());
            for p in &f.passages {
                out.extend(p.start.to_le_bytes());
                out.extend(p.end.to_le_bytes());
                text(&mut out, &p.title);
                out.extend(p.hash.to_le_bytes());
                out.extend((p.words.len() as u32).to_le_bytes());
                for (w, n) in &p.words {
                    out.extend(w.to_le_bytes());
                    out.push(*n);
                }
                out.extend(p.vector.v.iter().map(|&x| x as u8));
            }
        }
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Index> {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> Option<&'a [u8]> {
                let (a, b) = self.0.split_at_checked(n)?;
                self.0 = b;
                Some(a)
            }
            fn u32(&mut self) -> Option<u32> {
                Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
            }
            fn u64(&mut self) -> Option<u64> {
                Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
            }
            fn text(&mut self) -> Option<String> {
                let n = self.u32()? as usize;
                String::from_utf8(self.take(n)?.to_vec()).ok()
            }
        }
        let mut r = Reader(bytes.strip_prefix(MAGIC)?);
        let model = r.text()?;
        let dims = r.u32()? as usize;
        let mut files = BTreeMap::new();
        for _ in 0..r.u32()? {
            let rel = r.text()?;
            let (size, modified) = (r.u64()?, r.u64()?);
            let mut passages = Vec::new();
            for _ in 0..r.u32()? {
                let (start, end) = (r.u32()?, r.u32()?);
                let title = r.text()?;
                let hash = r.u64()?;
                let mut words = Vec::new();
                for _ in 0..r.u32()? {
                    words.push((r.u32()?, r.take(1)?[0]));
                }
                let v = r.take(dims)?.iter().map(|&b| b as i8).collect();
                passages.push(Passage {
                    start,
                    end,
                    title,
                    hash,
                    words,
                    vector: Vector::raw(v),
                });
            }
            files.insert(
                rel,
                File {
                    size,
                    modified,
                    passages,
                },
            );
        }
        r.0.is_empty().then_some(Index { model, files })
    }

    /// The index in `path`, when it is whole and of `model`.
    pub fn load(path: &Path, model: &str) -> Option<Index> {
        Index::from_bytes(&std::fs::read(path).ok()?).filter(|i| i.model == model)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // whole or not at all
        let part = path.with_extension("part");
        std::fs::write(&part, self.to_bytes())?;
        std::fs::rename(&part, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A passage's text and its vector.
    type Given<'a> = (&'a str, [f32; 3]);

    fn index(files: &[(&str, &[Given])]) -> Index {
        Index {
            model: "m".into(),
            files: files
                .iter()
                .map(|(rel, passages)| {
                    let passages = passages
                        .iter()
                        .enumerate()
                        .map(|(i, (text, v))| Passage {
                            start: i as u32 * 10,
                            end: i as u32 * 10 + 5,
                            title: format!("part {i}"),
                            hash: hash(text),
                            words: count_words(text),
                            vector: Vector::new(v),
                        })
                        .collect();
                    let f = File {
                        size: 3,
                        modified: 4,
                        passages,
                    };
                    (rel.to_string(), f)
                })
                .collect(),
        }
    }

    #[test]
    fn names_give_their_parts() {
        assert_eq!(
            words("parseHTTPLine(x)"),
            ["parse", "http", "line", "parsehttpline"]
        );
        assert_eq!(words("read_file"), ["read", "file", "read_file"]);
        assert_eq!(words("Žltý kôň"), ["zlty", "kon"]);
        assert!(words("a + b").is_empty());
    }

    #[test]
    fn meaning_and_words_find() {
        let i = index(&[
            ("a.rs", &[("fn open the door", [1.0, 0.0, 0.0])]),
            ("b.rs", &[("fn paint_wall", [0.0, 1.0, 0.0])]),
            ("c.rs", &[("fn other thing", [0.0, 0.0, 1.0])]),
        ]);
        let any = |_: usize, _: &str| true;
        // no word in common: the vector alone
        let q = Vector::new(&[0.1, 0.9, 0.0]);
        let f = search(&[&i], "colour the room", Some(&q), &any, 10);
        assert_eq!(f[0].rel, "b.rs");
        // without a vector: the words alone
        let f = search(&[&i], "paint_wall", None, &any, 10);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].rel.as_str(), f[0].start, f[0].end), ("b.rs", 0, 5));
        // only the files wanted
        let f = search(&[&i], "door", Some(&q), &|_, r| r == "c.rs", 10);
        assert!(f.iter().all(|f| f.rel == "c.rs"));
        assert!(search(&[], "door", Some(&q), &any, 10).is_empty());
    }

    #[test]
    fn one_file_does_not_fill_the_list() {
        let same: Vec<(&str, [f32; 3])> = vec![("door", [1.0, 0.0, 0.0]); 9];
        let i = index(&[("a.rs", &same), ("b.rs", &[("wall", [0.9, 0.4, 0.0])])]);
        let q = Vector::new(&[1.0, 0.0, 0.0]);
        let f = search(&[&i], "door", Some(&q), &|_, _| true, 10);
        assert_eq!(f.iter().filter(|f| f.rel == "a.rs").count(), PER_FILE);
        assert!(f.iter().any(|f| f.rel == "b.rs"));
    }

    #[test]
    fn it_is_kept_whole_or_not_read() {
        let i = index(&[
            (
                "a/ž.rs",
                &[("fn open", [1.0, -0.5, 0.0]), ("x y", [0.0; 3])],
            ),
            ("empty.rs", &[]),
        ]);
        let bytes = i.to_bytes();
        assert_eq!(Index::from_bytes(&bytes), Some(i.clone()));
        for n in [0, 5, 20, bytes.len() / 2, bytes.len() - 1] {
            assert_eq!(Index::from_bytes(&bytes[..n]), None, "{n}");
        }
        // lengths that are nonsense
        let mut bad = bytes.clone();
        bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Index::from_bytes(&bad), None);

        let dir = std::env::temp_dir().join(format!("nex-semantic-index-{}", std::process::id()));
        let path = dir.join("deep/i.idx");
        i.save(&path).unwrap();
        assert_eq!(Index::load(&path, "m"), Some(i));
        assert_eq!(Index::load(&path, "another"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_small_vector_keeps_its_direction() {
        let a: Vec<f32> = (0..768)
            .map(|i| ((i * 37) % 101) as f32 / 101.0 - 0.5)
            .collect();
        let b: Vec<f32> = (0..768)
            .map(|i| ((i * 53) % 97) as f32 / 97.0 - 0.5)
            .collect();
        let exact = {
            let dot: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
            let n = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
            dot / (n(&a) * n(&b))
        };
        let small = Vector::new(&a).cosine(&Vector::new(&b));
        assert!((exact - small).abs() < 0.01, "{exact} {small}");
        assert!((Vector::new(&a).cosine(&Vector::new(&a)) - 1.0).abs() < 1e-4);
    }
}
