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

    /// Keeps the content of a document that this device and the cloud last
    /// agreed on, for the next run: what both sides changed since can then
    /// be merged. Optional: without it, changes made on both sides while
    /// the application was closed end in a conflicted copy.
    fn store_base(&self, _id: &str, _bytes: &[u8]) {}
    /// What [`store_base`](Self::store_base) kept, if it still has it.
    fn load_base(&self, _id: &str) -> Option<Vec<u8>> {
        None
    }
    /// Forgets the content kept for one document, or for all of them.
    fn drop_base(&self, _id: Option<&str>) {}
    /// Keeps what the engine knows of the newest state of the encrypted
    /// cloud, for the next run and the other windows of this device.
    /// Optional: without it, old files are only noticed within a run and
    /// from what the devices recorded in the cloud.
    fn store_newest(&self, _text: &str) {}
    /// What [`store_newest`](Self::store_newest) kept.
    fn load_newest(&self) -> Option<String> {
        None
    }
    fn drop_newest(&self) {}
    /// The files that documents embed, where the host can keep some.
    fn embedded(&self) -> Option<&dyn crate::EmbeddedHost> {
        None
    }
    /// The files of synced folders, where the host has any (the browser
    /// has not).
    fn folders(&self) -> Option<&dyn crate::FolderHost> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// No account is linked.
    NotLinked,
    /// No response: offline, DNS, TLS...
    Network(String),
    /// The service no longer accepts the link; the user has to link again.
    Auth(String),
    /// The service asks to slow down, for this many seconds.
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

impl SyncError {
    /// The error for the user, naming the service.
    pub fn message(&self, provider: crate::Provider) -> String {
        let name = provider.name();
        match self {
            SyncError::NotLinked => format!("{name} is not linked"),
            SyncError::Network(e) => format!("cannot reach {name}: {e}"),
            SyncError::Auth(e) => format!("{name} link expired: {e}"),
            SyncError::RateLimited(s) => format!("{name} asks to wait {s} s"),
            SyncError::Api { status, summary } => format!("{name} error {status}: {summary}"),
        }
    }
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::NotLinked => write!(f, "the cloud is not linked"),
            SyncError::Network(e) => write!(f, "cannot reach the cloud: {e}"),
            SyncError::Auth(e) => write!(f, "the link to the cloud expired: {e}"),
            SyncError::RateLimited(s) => write!(f, "the cloud asks to wait {s} s"),
            SyncError::Api { status, summary } => write!(f, "cloud error {status}: {summary}"),
        }
    }
}

impl std::error::Error for SyncError {}
