//! A blocking HTTP client for extensions (ureq).

use anyhow::{anyhow, Result};
use std::io::Read;
use std::time::Duration;

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
}

/// Sends a request; 4xx and 5xx answers are returned, not errors.
pub fn send(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    redirects: u32,
) -> Result<Response> {
    let agent = ureq::AgentBuilder::new()
        .redirects(redirects)
        .timeout_connect(Duration::from_secs(30))
        // a server that says nothing more
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("NotepadEX/", env!("CARGO_PKG_VERSION")))
        .build();
    let mut request = agent.request(method, url);
    for (k, v) in headers {
        request = request.set(k, v);
    }
    let result = match body {
        Some(b) => request.send_bytes(b),
        None => request.call(),
    };
    let response = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(anyhow!("{url}: {e}")),
    };
    let headers = response
        .headers_names()
        .into_iter()
        .filter_map(|name| {
            let value = response.header(&name)?.to_string();
            Some((name, value))
        })
        .collect();
    Ok(Response {
        status: response.status(),
        headers,
        body: Box::new(response.into_reader()),
    })
}

/// GET returning the body, failing on an error status.
pub fn get(url: &str, headers: &[(String, String)]) -> Result<Vec<u8>> {
    body(url, send("GET", url, headers, None, 16)?)
}

/// The body of an answer, failing on an error status.
pub fn body(url: &str, r: Response) -> Result<Vec<u8>> {
    anyhow::ensure!(r.status < 400, "{url}: status code {}", r.status);
    let mut out = Vec::new();
    r.body.take(1 << 30).read_to_end(&mut out)?;
    Ok(out)
}
