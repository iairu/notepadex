//! Checkpoints, as in Zed: every message to the agent starts one, and
//! before the agent changes a file or a document, what was there is kept
//! in the message's checkpoint. "Restore Checkpoint" under a message puts
//! every file and document back as it was before that message, undoing
//! all the agent did since (the built-in agent's thread goes back to that
//! message too, for it to be edited and sent again).
//!
//! What the built-in agent changes is kept before each tool call; what an
//! external agent changes through the editor (`fs/write_text_file`), and
//! the files its edit, delete and move tool calls name, before they run.

use nex_core::fs;
use std::path::{Path, PathBuf};

/// The most files kept for one folder that is deleted or moved.
pub(super) const MAX_FILES: usize = 2000;
/// The most bytes kept for one checkpoint.
const MAX_BYTES: usize = 64 * 1024 * 1024;

/// One thing as it was.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    /// A file's bytes; `None` when there was no file (it is removed).
    File {
        path: PathBuf,
        content: Option<Vec<u8>>,
    },
    /// A folder; one that did not exist is removed if empty.
    Dir { path: PathBuf, existed: bool },
    /// An open document's text, by its tab's id.
    Doc { id: u64, text: String, clean: bool },
}

/// What one message's changes replaced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Checkpoint {
    pub saved: Vec<Saved>,
    bytes: usize,
    /// Something could not be kept (too large): restoring is partial.
    pub incomplete: bool,
}

impl Checkpoint {
    fn has_path(&self, path: &Path) -> bool {
        self.saved.iter().any(|s| match s {
            Saved::File { path: p, .. } | Saved::Dir { path: p, .. } => p == path,
            Saved::Doc { .. } => false,
        })
    }

    /// Keeps `path` as it is now (a folder with its files), unless this
    /// checkpoint has it already: the first state is the one restored.
    pub fn keep_path(&mut self, path: &Path) {
        if path.as_os_str().is_empty() || self.has_path(path) {
            return;
        }
        // a new file's missing folders go back to missing too
        if !fs::exists(path) {
            let mut missing = Vec::new();
            let mut dir = path.parent();
            while let Some(d) = dir {
                if d.as_os_str().is_empty() || fs::exists(d) {
                    break;
                }
                missing.push(d.to_path_buf());
                dir = d.parent();
            }
            for d in missing.into_iter().rev() {
                if !self.has_path(&d) {
                    self.saved.push(Saved::Dir {
                        path: d,
                        existed: false,
                    });
                }
            }
        }
        if fs::is_dir(path) {
            self.saved.push(Saved::Dir {
                path: path.to_path_buf(),
                existed: true,
            });
            let mut stack = vec![path.to_path_buf()];
            let mut files = 0;
            while let Some(d) = stack.pop() {
                let Ok(rd) = fs::list(&d) else {
                    continue;
                };
                for e in rd {
                    let p = e.path;
                    if e.dir {
                        if !self.has_path(&p) {
                            self.saved.push(Saved::Dir {
                                path: p.clone(),
                                existed: true,
                            });
                        }
                        stack.push(p);
                    } else if files < MAX_FILES {
                        files += 1;
                        self.keep_file(&p);
                    } else {
                        self.incomplete = true;
                    }
                }
            }
        } else {
            self.keep_file(path);
        }
    }

    fn keep_file(&mut self, path: &Path) {
        if self.has_path(path) {
            return;
        }
        let content = if fs::exists(path) {
            match fs::read(path) {
                Ok(b) if self.bytes + b.len() <= MAX_BYTES => {
                    self.bytes += b.len();
                    Some(b)
                }
                _ => {
                    self.incomplete = true;
                    return;
                }
            }
        } else {
            None
        };
        self.saved.push(Saved::File {
            path: path.to_path_buf(),
            content,
        });
    }

    /// Keeps an open document's text, unless this checkpoint has it.
    pub fn keep_doc(&mut self, id: u64, text: String, clean: bool) {
        if self
            .saved
            .iter()
            .any(|s| matches!(s, Saved::Doc { id: i, .. } if *i == id))
        {
            return;
        }
        self.bytes += text.len();
        self.saved.push(Saved::Doc { id, text, clean });
    }

    pub fn is_empty(&self) -> bool {
        self.saved.is_empty()
    }
}

/// What restoring did, for the window to follow: files written (to
/// reload their tabs), documents to set, and what failed.
#[derive(Debug, Default, PartialEq)]
pub struct Restored {
    pub files: Vec<PathBuf>,
    pub docs: Vec<(u64, String, bool)>,
    pub errors: Vec<String>,
}

/// Puts back what `checkpoints` kept, the latest first, so that the
/// earliest state of everything wins.
pub fn restore(checkpoints: &[Checkpoint]) -> Restored {
    let mut out = Restored::default();
    let mut remove_dirs = Vec::new();
    for cp in checkpoints.iter().rev() {
        for s in cp.saved.iter().rev() {
            match s {
                Saved::File { path, content } => {
                    let r = match content {
                        Some(bytes) => path
                            .parent()
                            .map_or(Ok(()), fs::create_dir_all)
                            .and_then(|_| nex_core::safe_write::write(path, bytes)),
                        None if fs::is_file(path) => remove_file(path),
                        None => Ok(()),
                    };
                    match r {
                        Ok(()) => out.files.push(path.clone()),
                        Err(e) => out.errors.push(format!("{}: {e}", path.display())),
                    }
                }
                Saved::Dir { path, existed } => {
                    if *existed {
                        if let Err(e) = fs::create_dir_all(path) {
                            out.errors.push(format!("{}: {e}", path.display()));
                        }
                    } else {
                        remove_dirs.push(path.clone());
                    }
                }
                Saved::Doc { id, text, clean } => {
                    out.docs.retain(|(i, _, _)| i != id);
                    out.docs.push((*id, text.clone(), *clean));
                }
            }
        }
    }
    // the deepest first; only empty ones (nothing of the user's is lost)
    remove_dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in remove_dirs {
        remove_empty(&d);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_file(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_empty(dir: &Path) {
    let _ = std::fs::remove_dir(dir);
}

#[cfg(target_arch = "wasm32")]
use fs::remove as remove_file;

/// (Removing a folder in a browser takes what is in it along.)
#[cfg(target_arch = "wasm32")]
fn remove_empty(dir: &Path) {
    if fs::is_listed(dir) && fs::list(dir).is_ok_and(|l| l.is_empty()) {
        let _ = fs::remove(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restoring_undoes_writes_creations_and_deletions() {
        let base = std::env::temp_dir().join(format!("nex-checkpoint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("old")).unwrap();
        std::fs::write(base.join("a.txt"), "one").unwrap();
        std::fs::write(base.join("old/b.txt"), "bee").unwrap();

        // message 1: edits a.txt, creates new/c.txt
        let mut first = Checkpoint::default();
        first.keep_path(&base.join("a.txt"));
        std::fs::write(base.join("a.txt"), "two").unwrap();
        first.keep_path(&base.join("new/c.txt"));
        std::fs::create_dir_all(base.join("new")).unwrap();
        std::fs::write(base.join("new/c.txt"), "sea").unwrap();
        // message 2: edits a.txt again, deletes the old folder
        let mut second = Checkpoint::default();
        second.keep_path(&base.join("a.txt"));
        std::fs::write(base.join("a.txt"), "three").unwrap();
        second.keep_path(&base.join("old"));
        std::fs::remove_dir_all(base.join("old")).unwrap();
        second.keep_doc(7, "doc".into(), true);
        second.keep_doc(7, "later".into(), false);

        // back to before message 2
        let r = restore(std::slice::from_ref(&second));
        assert!(r.errors.is_empty());
        assert_eq!(std::fs::read_to_string(base.join("a.txt")).unwrap(), "two");
        assert_eq!(
            std::fs::read_to_string(base.join("old/b.txt")).unwrap(),
            "bee"
        );
        assert_eq!(r.docs, vec![(7, "doc".into(), true)]);

        // back to before message 1
        let r = restore(&[first]);
        assert!(r.errors.is_empty());
        assert_eq!(std::fs::read_to_string(base.join("a.txt")).unwrap(), "one");
        assert!(!base.join("new").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
