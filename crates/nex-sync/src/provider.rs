//! The cloud services the engine syncs with, and the OAuth client of each.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A cloud storage service. Each keeps the documents in a folder of its
/// own that only NotepadEX reads and writes:
///
/// * Dropbox: `Apps/<app name>` (the app folder).
/// * Google Drive: the hidden application data folder, which the user does
///   not see in Drive and no other application reads.
/// * OneDrive: `Apps/<app name>` (the app folder, `special/approot`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    Dropbox,
    GoogleDrive,
    OneDrive,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Dropbox, Provider::GoogleDrive, Provider::OneDrive];

    /// The name the user knows.
    pub fn name(self) -> &'static str {
        match self {
            Provider::Dropbox => "Dropbox",
            Provider::GoogleDrive => "Google Drive",
            Provider::OneDrive => "OneDrive",
        }
    }

    /// A short, stable identifier, for settings files.
    pub fn key(self) -> &'static str {
        match self {
            Provider::Dropbox => "dropbox",
            Provider::GoogleDrive => "google_drive",
            Provider::OneDrive => "onedrive",
        }
    }

    pub fn from_key(key: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.key() == key.trim())
    }

    /// The hash of a document's content as this service reports it, which
    /// lets the engine compare a local document with the cloud without a
    /// download. Values of different services are not comparable.
    ///
    /// * Dropbox: its `content_hash` ([`crate::content_hash`]).
    /// * Google Drive: the same value, which the engine stores with each
    ///   file it writes (Drive's own checksums are of no use for this).
    /// * OneDrive: its `quickXorHash`.
    pub fn content_hash(self, bytes: &[u8]) -> String {
        match self {
            Provider::Dropbox | Provider::GoogleDrive => crate::hash::content_hash(bytes),
            Provider::OneDrive => crate::quickxor::quick_xor_hash(bytes),
        }
    }

    /// Whether the service can show the code to the user instead of
    /// sending the browser back to the application. Only Dropbox can:
    /// Google and Microsoft always redirect.
    pub fn shows_code(self) -> bool {
        self == Provider::Dropbox
    }

    /// Whether a client of this service needs a secret, even with PKCE.
    /// Google wants the "secret" of its desktop and web clients (which it
    /// says is not one for a desktop client); Dropbox and Microsoft do not.
    pub fn wants_secret(self) -> bool {
        self == Provider::GoogleDrive
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The application registered with a service that the user links: Dropbox
/// app key, Google OAuth client ID or Microsoft application (client) ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub provider: Provider,
    pub id: String,
    /// Only Google asks for one ([`Provider::wants_secret`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

impl Client {
    pub fn new(provider: Provider, id: impl Into<String>, secret: Option<String>) -> Client {
        Client {
            provider,
            id: id.into(),
            secret: secret.filter(|s| !s.is_empty()),
        }
    }

    pub fn dropbox(app_key: impl Into<String>) -> Client {
        Client::new(Provider::Dropbox, app_key, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for p in Provider::ALL {
            assert_eq!(Provider::from_key(p.key()), Some(p));
        }
        assert_eq!(Provider::from_key("box"), None);
        assert_eq!(
            serde_json::to_string(&Provider::GoogleDrive).unwrap(),
            "\"google_drive\""
        );
    }
}
