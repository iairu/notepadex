//! What the host hands an extension: worktrees, projects and key-value
//! stores, as the `extension` crate of zedex defines them, without the
//! async runtime.

use std::path::{Component, Path, PathBuf};

/// The name of a language server, as an extension's manifest gives it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanguageServerName(pub String);

/// A folder the extension may look at (zedex's `WorktreeDelegate`).
pub trait WorktreeDelegate: Send + Sync + 'static {
    fn id(&self) -> u64;
    fn root_path(&self) -> String;
    /// `path` is relative to the root, with `/` separators.
    fn read_text_file(&self, path: &str) -> anyhow::Result<String>;
    fn which(&self, binary_name: &str) -> Option<String>;
    fn shell_env(&self) -> Vec<(String, String)>;
}

/// The open project: NotepadEX has one worktree per folder it was asked
/// about (Folder as Workspace roots, or the folder of the file).
pub trait ProjectDelegate: Send + Sync + 'static {
    fn worktree_ids(&self) -> Vec<u64>;
}

/// Storage for `index-docs`.
pub trait KeyValueStoreDelegate: Send + Sync + 'static {
    fn insert(&self, key: String, value: String) -> anyhow::Result<()>;
}

/// A folder on disk.
#[derive(Debug, Clone)]
pub struct LocalWorktree {
    pub id: u64,
    pub root: PathBuf,
}

impl LocalWorktree {
    pub fn new(root: &Path) -> LocalWorktree {
        // a stable id per folder, as zedex's are stable per session
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in root.to_string_lossy().bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        LocalWorktree {
            id: h >> 12,
            root: root.to_path_buf(),
        }
    }
}

impl WorktreeDelegate for LocalWorktree {
    fn id(&self) -> u64 {
        self.id
    }

    fn root_path(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }

    fn read_text_file(&self, path: &str) -> anyhow::Result<String> {
        let rel = Path::new(path);
        anyhow::ensure!(
            rel.components().all(|c| matches!(c, Component::Normal(_))),
            "path {path:?} is not inside the worktree"
        );
        Ok(std::fs::read_to_string(self.root.join(rel))?)
    }

    fn which(&self, binary_name: &str) -> Option<String> {
        nex_lsp::install::which(binary_name, None, "").map(|p| p.to_string_lossy().into_owned())
    }

    fn shell_env(&self) -> Vec<(String, String)> {
        std::env::vars().collect()
    }
}

/// A project of the given worktrees.
pub struct LocalProject(pub Vec<u64>);

impl ProjectDelegate for LocalProject {
    fn worktree_ids(&self) -> Vec<u64> {
        self.0.clone()
    }
}

/// A key-value store kept as a JSON file.
pub struct JsonStore(pub PathBuf);

impl KeyValueStoreDelegate for JsonStore {
    fn insert(&self, key: String, value: String) -> anyhow::Result<()> {
        let mut map: serde_json::Map<String, serde_json::Value> = std::fs::read(&self.0)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        map.insert(key, value.into());
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.0, serde_json::to_vec(&map)?)?;
        Ok(())
    }
}
