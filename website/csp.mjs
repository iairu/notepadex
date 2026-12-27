// The Content-Security-Policy of the website and the web app: which scripts a
// page may run. Each page carries its own as a <meta> element, because the
// policy lists the hashes of the scripts inside that very page. The web app of
// an older release, or one served from another server, so keeps its own too.
// What a <meta> cannot say (frame-ancestors) is in vercel.json.
//
//   node csp.mjs dist/app/index.html    puts the web app's policy into its page

import { createHash } from "node:crypto";
import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const SITE = {
  "default-src": "'none'",
  "script-src": "'self'",
  "style-src": "'self' 'unsafe-inline'",
  "img-src": "'self' data:",
  "font-src": "'self'",
  "connect-src": "'self'",
  "manifest-src": "'self'",
  "base-uri": "'none'",
  "form-action": "'none'",
};

// connect-src lets everything through: AI servers, sync services, relays of
// Collaborate and the HTTP client's requests go where the user says. No eval:
// tasks run in app/task-worker.js, a file with rules of its own.
const APP = {
  "default-src": "'none'",
  "script-src": "'self' 'wasm-unsafe-eval'",
  "worker-src": "'self'",
  "style-src": "'self' 'unsafe-inline'",
  "img-src": "'self' data: blob:",
  // the videos that a document names, once the user lets it load them
  "media-src": "'self' data: blob: https:",
  "font-src": "'self' data:",
  "connect-src": "'self' http: https: ws: wss: data: blob:",
  // printing: a PDF in a hidden frame; ext/frame/, the sandbox of extensions
  "frame-src": "'self' blob:",
  "manifest-src": "'self'",
  "base-uri": "'none'",
  "form-action": "'none'",
};

const CHARSET = '<meta charset="utf-8">';

/** The page with its policy, which allows the scripts that are in it now. */
export function withPolicy(html, app = false) {
  if (!html.includes(CHARSET)) throw new Error("csp.mjs: the page has no " + CHARSET);
  const hashes = new Set();
  for (const [, attributes, code] of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script\b[^>]*>/gi)) {
    if (/\bsrc=|application\/ld\+json/i.test(attributes)) continue;
    hashes.add(`'sha256-${createHash("sha256").update(code).digest("base64")}'`);
  }
  const rules = { ...(app ? APP : SITE) };
  rules["script-src"] = [rules["script-src"], ...hashes].join(" ");
  const policy = Object.entries(rules).map((r) => r.join(" ")).join("; ");
  return html.replace(CHARSET, () => `${CHARSET}\n<meta http-equiv="Content-Security-Policy" content="${policy}">`);
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const file = process.argv[2];
  writeFileSync(file, withPolicy(readFileSync(file, "utf8"), true));
}
