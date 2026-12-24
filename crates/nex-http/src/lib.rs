//! The HTTP client of NotepadEX, without the networking: what a `.http`
//! (or `.rest`) file says, and what to send for it. The format is the one
//! of the REST Client extension of VS Code and the HTTP Client of the
//! JetBrains IDEs, as far as both agree.
//!
//! * [`parse`]: the requests of a file, `###` between them.
//! * [`vars`]: `{{variables}}` of the file, of the environment
//!   (`http-client.env.json`), of the system (`{{$uuid}}`) and of the
//!   responses to earlier requests (`{{login.response.body.$.token}}`).
//! * [`prepare`]: a request with its variables filled in, ready to send.
//! * [`curl`]: cURL commands to requests and back.
//! * [`script`]: the JavaScript before a request and on its response.
//! * [`grpc`]: gRPC messages, from JSON and back (not in the web app).
//! * [`format`]: responses as they are shown.

pub mod curl;
pub mod format;
#[cfg(not(target_arch = "wasm32"))]
pub mod grpc;
pub mod parse;
pub mod prepare;
pub mod script;
pub mod time;
pub mod vars;

pub use parse::{parse, Body, BodyPart, HttpFile, Request, Script, Version};
pub use prepare::{prepare, Kind, Prepared};
pub use vars::{Environments, Scope};

/// What came back for a request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    /// `OK`, `Not Found`; HTTP/2 servers send none.
    pub reason: String,
    /// `HTTP/1.1`, empty when it is not known.
    pub version: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The body was longer than what is kept.
    pub truncated: bool,
    /// The address that answered, after redirects.
    pub url: String,
    /// The redirects followed: status and where each led.
    pub redirects: Vec<(u16, String)>,
    pub millis: u64,
    /// The headers that came after the body.
    pub trailers: Vec<(String, String)>,
    /// How a gRPC call ended.
    pub grpc: Option<GrpcStatus>,
    /// What a WebSocket said, both ways.
    pub messages: Vec<Message>,
    /// What went wrong after the server had answered.
    pub trouble: Option<String>,
}

/// The outcome of a gRPC call.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrpcStatus {
    pub code: u32,
    pub message: String,
}

impl GrpcStatus {
    /// `NOT_FOUND`
    pub fn name(&self) -> &'static str {
        grpc_code(self.code)
    }
}

/// The name of a gRPC status code.
pub fn grpc_code(code: u32) -> &'static str {
    const NAMES: [&str; 17] = [
        "OK",
        "CANCELLED",
        "UNKNOWN",
        "INVALID_ARGUMENT",
        "DEADLINE_EXCEEDED",
        "NOT_FOUND",
        "ALREADY_EXISTS",
        "PERMISSION_DENIED",
        "RESOURCE_EXHAUSTED",
        "FAILED_PRECONDITION",
        "ABORTED",
        "OUT_OF_RANGE",
        "UNIMPLEMENTED",
        "INTERNAL",
        "UNAVAILABLE",
        "DATA_LOSS",
        "UNAUTHENTICATED",
    ];
    NAMES.get(code as usize).copied().unwrap_or("UNKNOWN")
}

/// A message of a WebSocket or of a gRPC stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Message {
    /// By this side.
    pub sent: bool,
    pub binary: bool,
    pub data: Vec<u8>,
    /// Milliseconds after the request was sent.
    pub millis: u64,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The body as text, in the character set the server names.
    pub fn text(&self) -> String {
        if self.grpc.is_some() || !self.messages.is_empty() {
            return String::from_utf8_lossy(&self.body).into_owned();
        }
        format::decode(&self.body, self.header("content-type"))
    }
}

/// The first header called `name`, ignoring case.
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// A request that was sent, and its response: what
/// `{{name.response.…}}` reads.
#[derive(Debug, Clone, Default)]
pub struct Exchange {
    pub request: Prepared,
    pub response: Response,
}
