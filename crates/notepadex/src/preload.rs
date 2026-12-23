//! Reading many files at once.
//!
//! A session of many documents, or many files opened together, would be
//! read and decoded one after the other while the window waits. Here all
//! processors read them first; opening them then takes them from here.

use nex_core::Document;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Fewer files than this are read as they are opened.
const FEW: usize = 4;
/// Bytes that are read ahead at most: the rest is read as it is opened.
const MOST: u64 = 1 << 30;

thread_local! {
    static READY: RefCell<HashMap<PathBuf, Document>> = RefCell::default();
}

/// Opens `files`, all of them read at once.
pub fn open(app: &mut crate::app::App, files: &[PathBuf]) {
    with_names(files, || {
        for f in files {
            app.open_path(f);
        }
    });
}

/// [`with`] files named as the user did: read under the names that
/// [`open_path`](crate::app::App::open_path) gives them.
pub fn with_names<R>(files: &[PathBuf], open: impl FnOnce() -> R) -> R {
    let names = files
        .iter()
        .filter_map(|f| nex_core::fs::canonicalize(f).ok())
        .map(|f| nex_core::wsl::normalize(&f))
        .collect();
    with(names, open)
}

/// Does `open` with `files` read ahead, those there is a document of only.
pub fn with<R>(files: Vec<PathBuf>, open: impl FnOnce() -> R) -> R {
    let ready = read(files);
    READY.with(|r| *r.borrow_mut() = ready);
    let result = open();
    // what was not opened after all
    READY.with(|r| r.borrow_mut().clear());
    result
}

/// [`Document::load`], or the document read ahead.
pub fn load(path: &Path) -> std::io::Result<Document> {
    match READY.with(|r| r.borrow_mut().remove(path)) {
        Some(doc) => Ok(doc),
        None => Document::load(path),
    }
}

fn read(files: Vec<PathBuf>) -> HashMap<PathBuf, Document> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    if crate::platform::IS_WEB || threads < 2 || files.len() < FEW {
        return HashMap::new();
    }
    let next = AtomicUsize::new(0);
    let bytes = AtomicU64::new(0);
    let work = || {
        let mut read = Vec::new();
        while let Some(path) = files.get(next.fetch_add(1, Relaxed)) {
            // a folder, a server's file, one that is gone
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            // (a huge one is not loaded at all: crate::huge_view)
            if !meta.is_file() || meta.len() > MOST / 4 {
                continue;
            }
            if bytes.fetch_add(meta.len(), Relaxed) + meta.len() > MOST {
                continue;
            }
            // one that fails says so when it is opened
            if let Ok(doc) = Document::load(path) {
                read.push((path.clone(), doc));
            }
        }
        read
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..threads.min(files.len()))
            .map(|_| s.spawn(work))
            .collect();
        all.into_iter()
            .flat_map(|t| t.join().unwrap_or_default())
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_files_are_read_ahead() {
        let dir = std::env::temp_dir().join(format!("nex_preload_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (0..20).map(|n| dir.join(format!("{n}.txt"))).collect();
        for (n, f) in files.iter().enumerate().skip(1) {
            std::fs::write(f, format!("file {n}")).unwrap();
        }
        with(files.clone(), || {
            // it is there without the file
            std::fs::remove_file(&files[7]).unwrap();
            let doc = load(&files[7]).unwrap();
            assert_eq!(doc.text(), "file 7");
            assert_eq!(doc.path.as_ref(), Some(&files[7]));
            // once: opened again it is read again
            assert!(load(&files[7]).is_err());
            assert!(load(&files[0]).is_err(), "never was there");
        });
        // nothing is kept
        std::fs::write(&files[3], "changed").unwrap();
        assert_eq!(load(&files[3]).unwrap().text(), "changed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
