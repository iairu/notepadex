//! Passwords, tokens and keys that belong to a setting: the GitHub Gist
//! token, the address of the chat webhook, the pairing key of the Web Clipper,
//! and the keys given to MCP servers and external agents. The settings files
//! hold at most the name of one, never the password.
//!
//! Each is a file of its own in `keys` in the settings folder of this
//! computer, encrypted with the key in the system's credential store
//! ([`crate::vault`]). So neither Settings Sync nor a settings folder in the
//! cloud takes them to another computer. Where [`vault::seal`] has no key (no
//! credential store, or a folder chosen with `-settingsDir`) the file is not
//! encrypted, but only the user can read it.
//!
//! The web app keeps none: what they are for is in the desktop app only.

/// What there is under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Kept {
    Nothing,
    Is(String),
    /// There is one, but it cannot be read now.
    Locked,
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::Kept;
    use crate::vault::{self, Opened};
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    const SEALED: &str = "sealed ";
    const PLAIN: &str = "plain ";

    /// The file of a password. Names also come from `agent.json`, which the
    /// user can edit: one that could lead out of the folder has no file.
    fn note(name: &str) -> Option<String> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        ok.then(|| format!("password-{name}"))
    }

    pub fn read(name: &str) -> Kept {
        let Some(note) = note(name) else {
            return Kept::Nothing;
        };
        let Some(text) = vault::read_note(&note) else {
            return if vault::has_note(&note) {
                Kept::Locked
            } else {
                Kept::Nothing
            };
        };
        let bytes = |t: &str| STANDARD.decode(t.trim()).ok();
        let text_of = |b: Vec<u8>| String::from_utf8(b).map_or(Kept::Locked, Kept::Is);
        if let Some(sealed) = text.strip_prefix(SEALED).and_then(bytes) {
            return match vault::open(sealed) {
                Opened::Content(b) => text_of(b),
                Opened::Locked | Opened::Damaged => Kept::Locked,
            };
        }
        let Some(plain) = text.strip_prefix(PLAIN).and_then(bytes) else {
            return Kept::Locked;
        };
        // stored while there was no credential store: is there one now?
        if let Some(sealed) = vault::seal(&plain) {
            let _ = vault::write_note(&note, &format!("{SEALED}{}", STANDARD.encode(sealed)));
        }
        text_of(plain)
    }

    pub fn put(name: &str, password: &str) -> bool {
        let Some(note) = note(name) else {
            return false;
        };
        let text = match vault::seal_or_refuse(password.as_bytes()) {
            Ok(Some(sealed)) => format!("{SEALED}{}", STANDARD.encode(sealed)),
            Ok(None) => format!("{PLAIN}{}", STANDARD.encode(password)),
            Err(_) => return false,
        };
        vault::write_note(&note, &text).is_ok()
            && vault::read_note(&note).as_deref() == Some(text.as_str())
    }

    pub fn remove(name: &str) -> bool {
        note(name).is_none_or(|n| vault::remove_note(&n))
    }

    /// Encrypts the passwords that are stored readable, now that there is a
    /// key.
    pub fn seal_all() {
        for name in vault::notes() {
            if let Some(name) = name.strip_prefix("password-") {
                read(name);
            }
        }
    }

    pub fn new_name() -> Option<String> {
        Some(vault::hex(&vault::random::<16>()?))
    }

    pub fn store_name() -> &'static str {
        vault::store_name()
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    pub fn read(_name: &str) -> super::Kept {
        super::Kept::Nothing
    }

    pub fn put(_name: &str, _password: &str) -> bool {
        false
    }

    pub fn remove(_name: &str) -> bool {
        true
    }

    pub fn new_name() -> Option<String> {
        None
    }

    pub fn store_name() -> &'static str {
        "the browser"
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use imp::seal_all;

/// What is kept under `name`. May wait for the credential store, once.
pub fn read(name: &str) -> Kept {
    imp::read(name)
}

/// The password kept under `name`, when it can be read.
pub fn get(name: &str) -> Option<String> {
    match read(name) {
        Kept::Is(p) => Some(p),
        Kept::Nothing | Kept::Locked => None,
    }
}

/// Keeps a password; an empty one is removed. True once it is on the disk:
/// only then may it be taken out of where it was.
#[must_use]
pub fn put(name: &str, password: &str) -> bool {
    if password.is_empty() {
        imp::remove(name)
    } else {
        imp::put(name, password)
    }
}

pub fn remove(name: &str) {
    imp::remove(name);
}

/// A name nothing is kept under yet.
pub fn new_name() -> Option<String> {
    imp::new_name()
}

/// Where the key to them is, for messages.
pub fn store_name() -> &'static str {
    imp::store_name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        for name in ["", "../x", "a/b", "a\\b", "a.b", &"a".repeat(65)] {
            assert_eq!(read(name), Kept::Nothing, "{name}");
            assert!(!put(name, "secret"), "{name}");
        }
    }
}
