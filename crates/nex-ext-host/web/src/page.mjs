// The app's side of the extensions that run in the web app. It is loaded
// when the first extension with code is needed.
//
// The code of extensions, and the npm programs they start, run in web
// workers of a hidden sandboxed frame (frame.js). They reach nothing by
// themselves: no network, no storage, nothing of the app's page. What they
// want they ask here, and what has to be allowed is asked for in the app
// (`allow`), with the same questions as on the desktop.

import { MODULES } from "./modules.mjs";
import { Units } from "./units.mjs";

const REGISTRY = "https://registry.npmjs.org/";
/** GitHub gives release files to no web page, so asking would be in vain. */
const CLOSED = /^https:\/\/(github\.com|codeload\.github\.com|[\w-]+\.githubusercontent\.com\/(github-production-)?release)/;
const NATIVE = "a web page cannot download programs from GitHub: that needs the desktop program";
/** The largest answer of a server. */
const MOST = 100 * 1024 * 1024;
/** Milliseconds an extension may calculate without asking for anything. */
const PATIENCE = 30_000;
/** Milliseconds after which an extension nobody asks is put away. */
const IDLE = 60_000;
/** The most programs at the same time. */
const PROGRAMS = 8;

const HOME = (id) => `/.notepadex/work/${id}`;
const message = (err) => String(err?.message ?? err);

/** { wasm(id), allow(id, kind, ...what), readFile(root, path), status(id, server, tag, text), log(id, text) } */
let app;
const units = new Units();

export function configure(callbacks) {
  app = callbacks;
}

// ----- the frame ------------------------------------------------------------

const address = (name) => {
  const url = new URL(`ext/${name}`, document.baseURI);
  if (globalThis.NOTEPADEX_BUILD) url.searchParams.set("v", globalThis.NOTEPADEX_BUILD);
  return url;
};

async function file(name, kind = "text") {
  const response = await fetch(address(name));
  if (!response.ok) throw new Error(`${name} could not be loaded: ${response.status}`);
  return response[kind]();
}

let opening;
/** Worker number -> what to call when it does not start. */
const failing = new Map();

function frame() {
  opening ??= new Promise((resolve, reject) => {
    const f = document.createElement("iframe");
    f.setAttribute("sandbox", "allow-scripts");
    f.setAttribute("aria-hidden", "true");
    f.hidden = true;
    f.title = "Extensions";
    f.referrerPolicy = "no-referrer";
    const timer = setTimeout(() => {
      f.remove();
      opening = undefined;
      reject(new Error("the sandbox for extensions does not start"));
    }, 20_000);
    addEventListener("message", (event) => {
      if (event.source !== f.contentWindow || !f.contentWindow) return;
      const { ready, failed, why } = event.data ?? {};
      if (ready) {
        clearTimeout(timer);
        resolve({ window: f.contentWindow, has: new Set() });
      } else if (failed) failing.get(failed)?.(String(why));
    });
    f.src = address("frame.html");
    document.body.append(f);
  });
  return opening;
}

let last = 0;

/** A worker of the sandbox: `kind` is host or node. */
class Worker {
  /** `ask(op, ...args)` answers it; `got(message)` hears the rest. */
  static async start(kind, ask, got, failed) {
    const { window, has } = await frame();
    const code = has.has(kind) ? undefined : await file(`${kind}.js`);
    const w = new Worker();
    w.id = ++last;
    w.window = window;
    const { port1, port2 } = new MessageChannel();
    w.port = port1;
    w.asking = 0;
    const ready = new Promise((resolve, reject) => {
      failing.set(w.id, (why) => (reject(new Error(why)), failed(why)));
      port1.onmessage = async ({ data }) => {
        w.heard = Date.now();
        if (data.ready) return resolve();
        if (data.ask === undefined) return got(data);
        w.asking++;
        const answer = await Promise.resolve()
          .then(() => ask(data.op, ...data.args))
          .then((ok) => ({ ok }), (err) => ({ err: message(err) }));
        w.asking--;
        w.heard = Date.now();
        port1.postMessage({ answer: data.ask, ...answer });
      };
    });
    window.postMessage({ start: kind, id: w.id, code }, "*", [port2]);
    has.add(kind);
    await ready;
    return w;
  }

  post(data) {
    this.port.postMessage(data);
  }

  stop() {
    failing.delete(this.id);
    this.port.close();
    this.window.postMessage({ stop: true, id: this.id }, "*");
  }
}

// ----- the network ------------------------------------------------------------

async function bytesOf(response) {
  const large = () => new Error("the answer is too large");
  if (Number(response.headers.get("content-length")) > MOST) throw large();
  const parts = [];
  let size = 0;
  for (const reader = response.body?.getReader(); reader; ) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.length;
    if (size > MOST) {
      reader.cancel();
      throw large();
    }
    parts.push(value);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  return all;
}

const site = (url) => new URL(url).host;

async function get(url, options = {}) {
  try {
    return await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer", ...options });
  } catch {
    // it does not say more: the site may not let other pages read it
    throw new Error(`${site(url)} does not answer, or not to web pages`);
  }
}

async function request(id, { method, url, headers, body, follow, any }) {
  if (CLOSED.test(url)) throw new Error(NATIVE);
  await app.allow(id, "web", method, url, body !== undefined);
  const response = await get(url, { method, headers, body, redirect: follow ? "follow" : "manual" });
  if (response.status >= 400 && !any) throw new Error(`failed to fetch '${url}': status code ${response.status}`);
  return { status: response.status || 302, headers: [...response.headers], body: await bytesOf(response) };
}

const HASHES = { sha512: "SHA-512", sha384: "SHA-384", sha256: "SHA-256", sha1: "SHA-1" };

/** Whether `bytes` are what the registry says: "sha512-<base64>", or SHA-1 in hexadecimal digits. */
async function genuine(bytes, integrity) {
  const text = String(integrity ?? "");
  const [, kind, sum] = /^(\w+)-([\w+/=]+)/.exec(text) ?? [];
  const name = HASHES[kind] ?? (/^[\da-f]{40}$/.test(text) ? "SHA-1" : undefined);
  if (!name) return false;
  const made = new Uint8Array(await crypto.subtle.digest(name, bytes));
  if (!sum) return [...made].map((b) => b.toString(16).padStart(2, "0")).join("") === text;
  return btoa(String.fromCharCode(...made)) === sum;
}

async function metaOf(name) {
  const response = await get(`${REGISTRY}${name.replace("/", "%2F")}`, { headers: { Accept: "application/vnd.npm.install-v1+json" } });
  if (!response.ok) throw new Error(`npm has no ${name}: ${response.status}`);
  return response.json();
}

// ----- extensions ---------------------------------------------------------------

/** Extension -> the promise of its worker. */
const hosts = new Map();

class Host {
  constructor(id) {
    this.id = id;
    this.calls = new Map();
    this.installing = false;
  }

  async start() {
    const wasm = app.wasm(this.id);
    if (!wasm) throw new Error("the extension is not installed");
    const parts = await units.parts(this.id, wasm);
    this.worker = await Worker.start("host", (op, ...args) => this.#answer(wasm, op, args), (m) => this.#done(m), (why) => this.#end(why));
    const kept = await units.of(this.id);
    this.worker.post({ init: { id: this.id, wasm: parts ? undefined : wasm, parts, units: kept } });
    this.timer = setInterval(() => this.#watch(), 5000);
    return this;
  }

  call(name, args, settings) {
    return new Promise((resolve, reject) => {
      const call = ++last;
      this.calls.set(call, { resolve, reject });
      this.worker.heard = Date.now();
      this.worker.post({ call, name, args, settings });
    });
  }

  #done({ done, text }) {
    const c = this.calls.get(done);
    this.calls.delete(done);
    c?.resolve(text);
  }

  // An extension that never comes back is ended, and one that nobody needs.
  #watch() {
    const silent = Date.now() - this.worker.heard;
    if (this.worker.asking) return;
    if (this.calls.size && silent > PATIENCE) this.#end("it took too long");
    else if (!this.calls.size && silent > IDLE) this.#end("");
  }

  #end(why) {
    if (hosts.get(this.id) === this.promise) hosts.delete(this.id);
    clearInterval(this.timer);
    this.worker?.stop();
    for (const c of this.calls.values()) c.reject(new Error(why || "it was stopped"));
    this.calls.clear();
  }

  end() {
    this.#end("");
  }

  async #answer(wasm, op, args) {
    const { id } = this;
    switch (op) {
      case "modules": {
        const bytes = await Promise.all(MODULES.map((m) => file(m, "arrayBuffer")));
        return Object.fromEntries(MODULES.map((m, i) => [m, new Uint8Array(bytes[i])]));
      }
      case "parts":
        return units.keepParts(id, wasm, args[0]);
      case "store":
        return units.store(id, args[0]);
      case "log":
        return app.log(id, String(args[0]));
      case "status":
        return app.status(id, String(args[0]), String(args[1]), String(args[2] ?? ""));
      case "readFile":
        return app.readFile(String(args[0]), String(args[1]));
      case "fetch":
        return request(id, args[0]);
      case "download": {
        const url = String(args[0]);
        return (await request(id, { method: "GET", url, headers: [], follow: true })).body;
      }
      case "githubLatest":
      case "githubTag":
        // (only good for a download)
        throw new Error(NATIVE);
      case "npmLatest":
        return (await metaOf(String(args[0])))["dist-tags"].latest;
      case "npmAllow":
        await app.allow(id, "npm", String(args[0]), String(args[1]), false);
        this.installing = true;
        return undefined;
      case "npmMeta":
        if (!this.installing) break;
        return metaOf(String(args[0]));
      case "npmTarball": {
        const url = String(args[0]);
        if (!this.installing || !url.startsWith(REGISTRY)) break;
        const response = await get(url);
        if (!response.ok) throw new Error(`${url}: ${response.status}`);
        const bytes = await bytesOf(response);
        if (!(await genuine(bytes, args[1]))) throw new Error(`${url} is not the file that npm names`);
        return bytes;
      }
    }
    throw new Error(`not allowed: ${op}`);
  }
}

function host(id) {
  if (!hosts.has(id)) {
    const h = new Host(id);
    h.promise = h.start().catch((err) => {
      if (hosts.get(id) === h.promise) hosts.delete(id);
      throw err;
    });
    hosts.set(id, h.promise);
  }
  return hosts.get(id);
}

/**
 * Calls function `name` of extension `id`; `args` and `settings` are JSON.
 * Resolves to JSON: { value }, { error }, { crash } or { missing: true }.
 */
export async function call(id, name, args, settings) {
  const h = await host(id);
  return h.call(name, JSON.parse(args), JSON.parse(settings));
}

/** The extension was changed: it starts anew when it is next needed. */
export function unload(id) {
  const h = hosts.get(id);
  hosts.delete(id);
  h?.then((x) => x.end(), () => {});
}

/** The extension was uninstalled: its files go. */
export function forget(id) {
  unload(id);
  return units.forget(id);
}

// ----- programs -----------------------------------------------------------------

let running = 0;

/**
 * Starts a program for Node.js of extension `extension`: `args` with its file
 * first. `root` is the URI of the opened folder; `lines` says that messages
 * are lines (MCP) and have no header (LSP). `received(text)` gets a message
 * as JSON, `printed(line)` what else it writes, `failed(why)` is called once
 * when it ends. Returns { post(text), stop() }.
 */
export function startProgram({ extension, args, env, root, cwd, lines }, received, printed, failed) {
  let worker;
  let over = false;
  const early = [];
  const stop = () => {
    if (over) return;
    over = true;
    running--;
    worker?.stop();
  };
  const end = (why) => {
    if (over) return;
    stop();
    failed(why);
  };
  running++;
  const got = (m) => {
    if (over) return;
    if (m.message) received(JSON.stringify(m.message));
    else if (m.line !== undefined) printed(String(m.line));
    else if (m.ended) end(String(m.ended));
  };
  const ask = (op, what) => {
    if (op === "fetch") return request(extension, what);
    throw new Error(`not allowed: ${op}`);
  };
  const start = async () => {
    if (running > PROGRAMS) throw new Error(`${PROGRAMS} programs of extensions run already`);
    const w = await Worker.start("node", ask, got, end);
    if (over) return w.stop();
    const home = HOME(extension);
    const kept = await units.of(extension);
    if (over) return w.stop();
    w.post({ init: { units: kept, home, argv: ["/usr/bin/node", ...args], env, cwd: cwd ?? home, root, lines } });
    worker = w;
    for (const m of early.splice(0)) w.post(m);
  };
  start().catch((err) => end(message(err)));
  return {
    post: (text) => {
      const m = { message: JSON.parse(text) };
      if (worker) worker.post(m);
      else early.push(m);
    },
    stop,
  };
}
