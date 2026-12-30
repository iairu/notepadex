//! Requests to the Ollama server: on a thread of their own with ureq on
//! the desktop, with the browser's fetch in the web app. Either way the
//! answer comes back through `done`, once.

/// What a request brings back: the body, or what went wrong.
pub type Answer = Result<String, String>;

/// The message of an error answer: Ollama's `{"error": "..."}`, else the
/// body.
fn status_error(code: u16, body: &str) -> String {
    let msg = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    crate::said!("Ollama answered {code}: {msg}")
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use std::time::Duration;

    /// The page's origin: none on the desktop.
    pub fn page_origin() -> Option<String> {
        None
    }

    /// GET (no body) or POST `body` to `url`.
    pub fn send(
        url: String,
        body: Option<String>,
        timeout_ms: u32,
        done: impl FnOnce(Answer) + Send + 'static,
    ) {
        std::thread::spawn(move || done(fetch(&url, body, timeout_ms)));
    }

    /// POST what `make` gives, made on the request's thread.
    pub fn send_made(
        url: String,
        make: impl FnOnce() -> String + Send + 'static,
        timeout_ms: u32,
        done: impl FnOnce(Answer) + Send + 'static,
    ) {
        std::thread::spawn(move || done(fetch(&url, Some(make()), timeout_ms)));
    }

    /// Waits for the answer: not for the window's thread.
    pub fn fetch(url: &str, body: Option<String>, timeout_ms: u32) -> Answer {
        // Ollama is reached directly: a system proxy (HTTP_PROXY)
        // would send even 127.0.0.1 through it
        let agent = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_millis(timeout_ms as u64))
            .build();
        let result = match &body {
            Some(b) => agent
                .post(url)
                .set("Content-Type", "application/json")
                .send_string(b),
            None => agent.get(url).call(),
        };
        match result {
            Ok(r) => r
                .into_string()
                .map_err(|e| format!("Ollama's answer could not be read: {e}")),
            Err(ureq::Error::Status(code, r)) => {
                Err(status_error(code, &r.into_string().unwrap_or_default()))
            }
            Err(ureq::Error::Transport(t)) => Err(format!(
                "Cannot reach Ollama ({t}). Is it running? Start it with \"ollama serve\"."
            )),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(module = "/src/ai_complete/web.js")]
    extern "C" {
        #[wasm_bindgen(js_name = aiFetch)]
        fn ai_fetch(method: &str, url: &str, body: &str, timeout_ms: u32, deliver: &JsValue);
        #[wasm_bindgen(js_name = pageOrigin)]
        fn page_origin_js() -> String;
    }

    /// The page's origin, which Ollama has to allow (OLLAMA_ORIGINS).
    pub fn page_origin() -> Option<String> {
        Some(page_origin_js())
    }

    /// POST what `make` gives.
    pub fn send_made(
        url: String,
        make: impl FnOnce() -> String + Send + 'static,
        timeout_ms: u32,
        done: impl FnOnce(Answer) + Send + 'static,
    ) {
        send(url, Some(make()), timeout_ms, done);
    }

    pub fn send(
        url: String,
        body: Option<String>,
        timeout_ms: u32,
        done: impl FnOnce(Answer) + Send + 'static,
    ) {
        let deliver = Closure::once_into_js(move |status: u32, text: String| {
            done(match status {
                200..=299 => Ok(text),
                0 => Err(format!(
                    "Cannot reach Ollama ({text}). Is it running, and does it allow this page? Set OLLAMA_ORIGINS={} and restart Ollama.",
                    page_origin_js()
                )),
                code => Err(status_error(code as u16, &text)),
            })
        });
        let method = if body.is_some() { "POST" } else { "GET" };
        ai_fetch(
            method,
            &url,
            body.as_deref().unwrap_or(""),
            timeout_ms,
            &deliver,
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use imp::fetch;
pub use imp::{page_origin, send, send_made};
