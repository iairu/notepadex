//! The files of synced folders, as the engine asks its host for them.
//!
//! Paths are relative to the synced folder, with `/` between their parts.

/// Tells whether a file changed without reading it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    /// When it was modified, in nanoseconds since 1970.
    pub modified_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    pub path: String,
    pub stamp: Stamp,
}

/// What is in a synced folder of this device.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub files: Vec<LocalFile>,
    /// Files and folders that could not be looked at (`""`: something of
    /// the folder itself): what is in them is unknown, not deleted.
    pub unreadable: Vec<String>,
}

/// One kept version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub path: String,
    /// When it was kept, in milliseconds since 1970.
    pub at_ms: u64,
    /// Names its content ([`FolderHost::kept`]); `None`: the file was
    /// deleted then.
    pub content: Option<String>,
    pub size: u64,
    /// It came from another device.
    pub arrived: bool,
}

/// The file system as synced folders need it, and a store for what the
/// engine keeps of them. All calls block.
pub trait FolderHost {
    /// Whether this process is the one that syncs the folders: only one
    /// may at a time. Asked in every round.
    fn acquire(&self) -> bool;
    /// The files of a folder, without those that are not to be synced.
    /// Fails when the folder is not there.
    fn scan(&self, root: &str) -> Result<Scan, String>;
    /// Whether there is anything at this path, synced or not.
    fn exists(&self, root: &str, path: &str) -> bool;
    /// Fails when the file changes while it is read.
    fn read(&self, root: &str, path: &str) -> Result<(Stamp, Vec<u8>), String>;
    /// Writes a file in one step. `over` is the state the file must still
    /// have; `None`: there must be no file.
    fn write(
        &self,
        root: &str,
        path: &str,
        bytes: &[u8],
        over: Option<Stamp>,
    ) -> Result<Stamp, String>;
    /// Removes a file that still has this state, and the folders this
    /// leaves empty.
    fn remove(&self, root: &str, path: &str, stamp: Stamp) -> Result<(), String>;

    /// What the engine noted about a folder in an earlier round.
    fn load_index(&self, folder: &str) -> Option<String>;
    fn save_index(&self, folder: &str, text: &str);
    /// Forgets the notes about one folder, or about all of them.
    fn drop_index(&self, folder: Option<&str>);

    /// Keeps a version of a file (`None`: it is deleted now), unless it is
    /// the same as the last one kept. Returns the name of its content.
    fn keep(
        &self,
        folder: &str,
        path: &str,
        bytes: Option<&[u8]>,
        at_ms: u64,
        arrived: bool,
    ) -> Result<Option<String>, String>;
    /// The content of a kept version.
    fn kept(&self, folder: &str, content: &str) -> Option<Vec<u8>>;
}

/// Where an embedded file of a document is on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    /// In the folder of the document's file, or below it.
    Beside(&'a str),
    /// In the folder the host keeps for the document with this id, which has
    /// no file here.
    Kept(&'a str),
}

/// The files that documents embed ([`SyncEngine::set_embedded`]), and a store
/// for what the engine keeps of them. All calls block. A path never leads out
/// of its place, not through a link either.
///
/// [`SyncEngine::set_embedded`]: crate::SyncEngine::set_embedded
pub trait EmbeddedHost {
    /// The state of a file; `None`: there is none.
    fn stamp(&self, place: Place, path: &str) -> Result<Option<Stamp>, String>;
    /// Fails when the file changes while it is read.
    fn read(&self, place: Place, path: &str) -> Result<(Stamp, Vec<u8>), String>;
    /// Writes a file in one step. `over` as for [`FolderHost::write`].
    fn write(
        &self,
        place: Place,
        path: &str,
        bytes: &[u8],
        over: Option<Stamp>,
    ) -> Result<Stamp, String>;
    /// What the engine noted about the files of a document.
    fn load_index(&self, doc: &str) -> Option<String>;
    fn save_index(&self, doc: &str, text: &str);
}

/// Why a file cannot be synced: a name that some system cannot have.
pub fn bad_name(path: &str) -> Option<&'static str> {
    if path.is_empty() || path.starts_with('/') {
        return Some("it has no name");
    }
    if path.len() > 380 {
        return Some("its path is too long");
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Some("it has no proper name");
        }
        if part
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        {
            return Some("its name has characters that not every system allows");
        }
        if part.ends_with([' ', '.']) || part.starts_with(' ') {
            return Some("its name starts with a space, or ends with a space or a dot");
        }
        let stem = part.split('.').next().unwrap_or_default();
        let device = |name: &str| stem.eq_ignore_ascii_case(name);
        let numbered = stem.len() == 4
            && stem.is_ascii()
            && matches!(stem[..3].to_ascii_uppercase().as_str(), "COM" | "LPT")
            && stem.as_bytes()[3].is_ascii_digit();
        if numbered || ["CON", "PRN", "AUX", "NUL"].into_iter().any(device) {
            return Some("Windows has no files of this name");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_every_system_can_have() {
        for good in ["a.txt", "Notes/2026/Plan ž.md", ".vscode/x", "console.log"] {
            assert_eq!(bad_name(good), None, "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a//b",
            "C:/x",
            "a\\b",
            "what?.md",
            "end. ",
            "dir./x",
            "nul.txt",
            "a/COM1",
        ] {
            assert!(bad_name(bad).is_some(), "{bad}");
        }
    }
}
