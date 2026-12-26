//! Parts of other files that belong to what is being written: of the open
//! documents, and of files in the same folder that the text names (an
//! import). The parts that share the most names with the text around the
//! caret are taken, a rare name counting more than a common one.
//!
//! Files that hold secrets by their name (`.env`, private keys) are left
//! out, and secrets in the others are hidden.

use super::predict::names;
use nex_core::FrozenText;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most of all parts together, and how many there are.
const MAX_CHARS: usize = 4_000;
const MAX_PARTS: usize = 4;
const PART_LINES: usize = 24;
/// Larger documents are not looked through.
pub const MAX_BYTES: usize = 300_000;
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILES: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct Snippet {
    pub file: String,
    pub text: String,
}

/// Where to look; [`Sources::find`] does it, away from the window's
/// thread on the desktop.
#[derive(Default)]
pub struct Sources {
    /// The other open documents, by name.
    pub open: Vec<(String, FrozenText)>,
    /// The file's folder, to look for files it names, and the files of it
    /// that are open.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub folder: Option<PathBuf>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub skip: Vec<PathBuf>,
    /// The file's own text around the caret.
    pub text: String,
    /// Hide the secrets in the parts.
    pub hide: bool,
}

/// A file that is likely to hold passwords or keys.
pub fn is_secret(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    name.starts_with(".env")
        || ext == "env"
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || [".netrc", ".npmrc", ".pypirc", ".pgpass", ".htpasswd"].contains(&name.as_str())
        || [
            "pem", "key", "pfx", "p12", "kdbx", "keystore", "jks", "ppk", "age", "gpg", "asc",
        ]
        .contains(&ext)
        || name.contains("secret")
        || name.contains("credential")
        || name.contains("password")
}

impl Sources {
    pub fn find(self) -> Vec<Snippet> {
        let mut texts: Vec<(String, String)> = self
            .open
            .into_iter()
            .map(|(n, t)| (n, super::lf(&t.into_text())))
            .collect();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(dir) = &self.folder {
            texts.extend(named_files(dir, &self.text, &self.skip));
        }
        if self.hide {
            for (_, t) in &mut texts {
                if let std::borrow::Cow::Owned(hidden) = crate::leaks::hide(t) {
                    *t = hidden;
                }
            }
        }
        pick(&texts, &self.text)
    }
}

/// The files of `dir` whose names (without the extension) are in `text`.
#[cfg(not(target_arch = "wasm32"))]
fn named_files(dir: &Path, text: &str, skip: &[PathBuf]) -> Vec<(String, String)> {
    let named: HashSet<&str> = names(text).collect();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .take(1_000)
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() > 2 && named.contains(s))
                && !skip.contains(p)
                && !is_secret(p)
                && p.metadata()
                    .is_ok_and(|m| m.is_file() && m.len() as usize <= MAX_BYTES)
        })
        .take(MAX_FILES)
        .filter_map(|p| {
            let text = String::from_utf8(std::fs::read(&p).ok()?).ok()?;
            let name = p.file_name()?.to_string_lossy().into_owned();
            (!text.contains('\0')).then(|| (name, super::lf(&text)))
        })
        .collect()
}

/// The parts of `texts` that share the most names with `text`.
fn pick(texts: &[(String, String)], text: &str) -> Vec<Snippet> {
    let wanted: HashSet<&str> = names(text).filter(|n| n.len() > 2).collect();
    struct Part<'a> {
        file: &'a str,
        text: String,
        shared: HashSet<&'a str>,
    }
    let mut parts: Vec<Part> = Vec::new();
    for (file, t) in texts {
        let lines: Vec<&str> = t.lines().collect();
        for chunk in lines.chunks(PART_LINES) {
            let shared: HashSet<&str> = chunk
                .iter()
                .flat_map(|l| names(l))
                .filter(|n| wanted.contains(n))
                .collect();
            // very long lines are data, not text
            if shared.is_empty() || chunk.iter().any(|l| l.len() > 400) {
                continue;
            }
            parts.push(Part {
                file,
                text: chunk.join("\n").trim_matches('\n').to_string(),
                shared,
            });
        }
    }
    let mut common: HashMap<&str, f32> = HashMap::new();
    for p in &parts {
        for n in &p.shared {
            *common.entry(n).or_default() += 1.0;
        }
    }
    let score = |p: &Part| p.shared.iter().map(|n| 1.0 / common[n]).sum::<f32>();
    let mut scored: Vec<(f32, &Part)> = parts.iter().map(|p| (score(p), p)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut left = MAX_CHARS;
    let mut out = Vec::new();
    for (_, p) in scored {
        if out.len() == MAX_PARTS {
            break;
        }
        if p.text.len() <= left {
            left -= p.text.len();
            out.push(Snippet {
                file: p.file.to_string(),
                text: p.text.clone(),
            });
        }
    }
    out
}

/// The parts as a comment in the file's language, for models that go on
/// with the text itself; empty in a language without comments.
pub fn as_comment(parts: &[Snippet], language: &str) -> String {
    let (line, start, end) = crate::textops::comment_symbols(language);
    let mut out = String::new();
    for p in parts {
        let text = format!("{}:\n{}", p.file, p.text);
        if !line.is_empty() {
            for l in text.lines() {
                out += format!("{line} {l}").trim_end();
                out.push('\n');
            }
        } else if !start.is_empty() && !end.is_empty() && !text.contains(end) {
            out += &format!("{start} {text}\n{end}\n");
        }
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_part_that_shares_rare_names_comes_first() {
        let filler = "let value = other;\n".repeat(PART_LINES);
        let a = format!("{filler}fn send_invoice(value: u32) {{\n}}\n{filler}");
        let texts = vec![
            ("a.rs".to_string(), a),
            ("b.rs".to_string(), "nothing here".to_string()),
        ];
        let got = pick(&texts, "let value = send_invoice(");
        assert!(got[0].text.contains("fn send_invoice"));
        assert!(got.iter().all(|s| s.file == "a.rs"));
        assert!(got.iter().map(|s| s.text.len()).sum::<usize>() <= MAX_CHARS);
    }

    #[test]
    fn named_files_of_the_folder_but_no_secrets() {
        let dir = std::env::temp_dir().join(format!("nex-related-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, t) in [
            ("invoice.py", "def send(): pass"),
            ("unrelated.py", "x"),
            ("invoice.key", "KEY"),
        ] {
            std::fs::write(dir.join(n), t).unwrap();
        }
        let got = named_files(&dir, "from invoice import send", &[]);
        assert_eq!(got, [("invoice.py".into(), "def send(): pass".to_string())]);
        assert!(named_files(&dir, "import invoice", &[dir.join("invoice.py")]).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        for s in [
            ".env",
            ".env.local",
            "server.pem",
            "id_rsa",
            "my-secrets.yaml",
        ] {
            assert!(is_secret(Path::new(s)), "{s}");
        }
        assert!(!is_secret(Path::new("environment.rs")) && !is_secret(Path::new("keyboard.rs")));
    }

    #[test]
    fn parts_become_comments() {
        let s = [Snippet {
            file: "a".into(),
            text: "one\n\ntwo".into(),
        }];
        assert_eq!(as_comment(&s, "rust"), "// a:\n// one\n//\n// two\n\n");
        assert!(as_comment(&s, "css").starts_with("/* a:\none"));
        assert_eq!(as_comment(&s, "normal"), "");
    }
}
