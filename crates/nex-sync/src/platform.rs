//! What the engine needs from its host.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Header lookup, case-insensitive as HTTP requires.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// The host: desktop (blocking HTTP on a worker thread) or browser (fetch).
///
/// `http` returns `Ok` for every response that has a status, whatever the
/// status is, and `Err` only when no response arrived.
#[allow(async_fn_in_trait)]
pub trait Platform {
    async fn http(&self, request: HttpRequest) -> Result<HttpResponse, String>;
    /// Cryptographically secure random bytes.
    fn random_bytes(&self, buf: &mut [u8]);
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// No account is linked.
    NotLinked,
    /// No response: offline, DNS, TLS...
    Network(String),
    /// Dropbox no longer accepts the link; the user has to link again.
    Auth(String),
    /// Dropbox asks to slow down, for this many seconds.
    RateLimited(u64),
    /// Any other answer of the API.
    Api { status: u16, summary: String },
}

impl SyncError {
    pub(crate) fn is_conflict(&self, what: &str) -> bool {
        matches!(self, SyncError::Api { status: 409, summary } if summary.contains(what))
    }

    /// Errors that concern one document and must not stop the others.
    pub(crate) fn is_local_to_document(&self) -> bool {
        matches!(self, SyncError::Api { status, .. } if *status != 401)
    }
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::NotLinked => write!(f, "Dropbox is not linked"),
            SyncError::Network(e) => write!(f, "cannot reach Dropbox: {e}"),
            SyncError::Auth(e) => write!(f, "Dropbox link expired: {e}"),
            SyncError::RateLimited(s) => write!(f, "Dropbox asks to wait {s} s"),
            SyncError::Api { status, summary } => write!(f, "Dropbox error {status}: {summary}"),
        }
    }
}

impl std::error::Error for SyncError {}
