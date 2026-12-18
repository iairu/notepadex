// The web app's requests to the Ollama server (crates/notepadex/src/ai_complete).
//
// The body goes as text/plain, so the browser sends the request without
// asking first (no preflight). Ollama reads the JSON all the same, and
// answers a page whose origin is in OLLAMA_ORIGINS.

// Calls `deliver(status, text)` once: the HTTP status and the body, or
// status 0 and the reason when the server could not be reached.
export function aiFetch(method, url, body, timeoutMs, deliver) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), timeoutMs);
  const init = { method, signal: ctl.signal };
  if (body) init.body = body;
  fetch(url, init)
    .then(async (r) => {
      const text = await r.text();
      clearTimeout(timer);
      deliver(r.status, text);
    })
    .catch((err) => {
      clearTimeout(timer);
      deliver(0, String(err && err.message ? err.message : err));
    });
}

// The page's origin ("https://www.notepadex.com"), for OLLAMA_ORIGINS.
export function pageOrigin() {
  return window.location.origin;
}
