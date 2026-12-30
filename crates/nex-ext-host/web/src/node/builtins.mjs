// The modules of Node.js for programs in a browser. What only an operating
// system can do (other programs, servers) fails as it does on a system that
// does not allow it.

import EventEmitter from "events";
import path from "path-browserify";
import util from "util/util.js";
import hash from "create-hash/browser.js";
import { StringDecoder } from "string_decoder/lib/string_decoder.js";
import { Buffer, module as buffer } from "./buffer.mjs";
import { stream, web, Readable, Writable } from "./stream.mjs";
import { makeFs } from "./fs.mjs";
import { timers } from "./process.mjs";
import { makeHttp } from "./http.mjs";
import { functionOf } from "../evaluate.mjs";

const problem = (code, text) => Object.assign(new Error(text), { code, errno: -1 });
const cannot = (what) => () => {
  throw problem("ENOTSUP", `${what} is not there in a browser`);
};

path.posix = path;
// (enough for programs that ask what Windows would do)
path.win32 = { ...path, sep: "\\", delimiter: ";" };
path.win32.posix = path;
path.win32.win32 = path.win32;
path.toNamespacedPath ??= (p) => p;
path.matchesGlob ??= () => false;

// ----- util

const CUSTOM = Symbol.for("nodejs.util.promisify.custom");
const promisify = (f) => {
  if (f[CUSTOM]) return f[CUSTOM];
  const out = function (...args) {
    return new Promise((ok, fail) => f.call(this, ...args, (err, value) => (err ? fail(err) : ok(value))));
  };
  return Object.assign(Object.setPrototypeOf(out, Object.getPrototypeOf(f)), f);
};
promisify.custom = CUSTOM;

function parseArgs({ args = [], options = {}, strict = true, allowPositionals = !strict, tokens } = {}) {
  const values = Object.create(null);
  const positionals = [];
  const byShort = Object.fromEntries(Object.entries(options).filter(([, o]) => o.short).map(([n, o]) => [o.short, n]));
  const set = (name, value) => {
    const o = options[name];
    if (!o && strict) throw problem("ERR_PARSE_ARGS_UNKNOWN_OPTION", `Unknown option '--${name}'`);
    if (o?.multiple) (values[name] ??= []).push(value);
    else values[name] = value;
  };
  for (let i = 0; i < args.length; i++) {
    const m = /^--([^=]+)(?:=([^]*))?$/.exec(args[i]) ?? /^-(\w)([^]+)?$/.exec(args[i]);
    if (args[i] === "--") {
      positionals.push(...args.slice(i + 1));
      break;
    }
    if (!m) {
      if (!allowPositionals) throw problem("ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL", `Unexpected argument '${args[i]}'`);
      positionals.push(args[i]);
      continue;
    }
    const name = args[i].startsWith("--") ? m[1] : (byShort[m[1]] ?? m[1]);
    set(name, options[name]?.type === "string" ? (m[2] ?? args[++i]) : (m[2] ?? true));
  }
  for (const [n, o] of Object.entries(options)) if (o.default !== undefined && !(n in values)) values[n] = o.default;
  return { values, positionals, ...(tokens && { tokens: [] }) };
}

const same = (a, b) => {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) return false;
  if (Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
  if (a instanceof Date) return a.getTime() === b.getTime();
  if (a instanceof RegExp) return String(a) === String(b);
  if (a instanceof Map) return a.size === b.size && [...a].every(([k, v]) => b.has(k) && same(v, b.get(k)));
  if (a instanceof Set) return a.size === b.size && [...a].every((v) => b.has(v));
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((k) => Object.hasOwn(b, k) && same(a[k], b[k]));
};

const plain = (s) => s.replace(/[\u001b\u009b][[()#;?]*(?:\d{1,4}(?:;\d{0,4})*)?[\dA-ORZcf-nqry=><]/g, "");
const debuglog = () => Object.assign(() => {}, { enabled: false });

const moreUtil = {
  promisify, parseArgs, debuglog, debug: debuglog,
  TextEncoder, TextDecoder,
  isDeepStrictEqual: same,
  stripVTControlCharacters: plain,
  styleText: (_, text) => text,
  toUSVString: (s) => String(s).toWellFormed?.() ?? String(s),
  getSystemErrorName: (n) => String(n),
  aborted: (signal) => new Promise((ok) => signal.addEventListener("abort", ok)),
  types: {
    ...util.types,
    isExternal: () => false,
    isModuleNamespaceObject: (v) => v?.[Symbol.toStringTag] === "Module",
    isKeyObject: () => false,
    isCryptoKey: () => false,
  },
};
Object.assign(util, moreUtil);
util.inspect.defaultOptions ??= {};

// ----- events

const once = (emitter, name, options) =>
  new Promise((ok, fail) => {
    if (emitter instanceof EventTarget) return emitter.addEventListener(name, (...a) => ok(a), { once: true });
    const onError = (err) => (emitter.off(name, onEvent), fail(err));
    const onEvent = (...args) => (emitter.off("error", onError), ok(args));
    emitter.once(name, onEvent);
    if (name !== "error") emitter.once("error", onError);
    options?.signal?.addEventListener("abort", () => fail(options.signal.reason), { once: true });
  });
async function* onEach(emitter, name, options) {
  const waiting = [];
  let wake = () => {};
  const listener = (...args) => (waiting.push(args), wake());
  emitter.on(name, listener);
  options?.signal?.addEventListener("abort", () => wake(), { once: true });
  try {
    while (!options?.signal?.aborted) {
      if (waiting.length) yield waiting.shift();
      else await new Promise((ok) => (wake = ok));
    }
  } finally {
    emitter.off(name, listener);
  }
}
Object.assign(EventEmitter, {
  EventEmitter, once, on: onEach, captureRejectionSymbol: Symbol.for("nodejs.rejection"), errorMonitor: Symbol("events.errorMonitor"),
  setMaxListeners() {},
  getEventListeners: (e, name) => e.listeners?.(name) ?? [],
  addAbortListener: (signal, f) => (signal.addEventListener("abort", f, { once: true }), { [Symbol.dispose ?? Symbol.for("dispose")]() {} }),
  EventEmitterAsyncResource: class extends EventEmitter {},
});

// ----- assert

class AssertionError extends Error {
  constructor(o) {
    super(o?.message ?? "The expression evaluated to a falsy value");
    Object.assign(this, o, { name: "AssertionError", code: "ERR_ASSERTION" });
  }
}
const fails = (message, more) => {
  throw message instanceof Error ? message : new AssertionError({ message, ...more });
};
const assert = (v, m) => void (v || fails(m));
Object.assign(assert, {
  ok: assert, AssertionError, strict: assert,
  equal: (a, b, m) => void (a == b || fails(m ?? `${a} == ${b}`)),
  notEqual: (a, b, m) => void (a != b || fails(m ?? `${a} != ${b}`)),
  strictEqual: (a, b, m) => void (Object.is(a, b) || fails(m ?? `${util.inspect(a)} !== ${util.inspect(b)}`)),
  notStrictEqual: (a, b, m) => void (!Object.is(a, b) || fails(m)),
  deepEqual: (a, b, m) => void (same(a, b) || fails(m)),
  deepStrictEqual: (a, b, m) => void (same(a, b) || fails(m)),
  notDeepStrictEqual: (a, b, m) => void (!same(a, b) || fails(m)),
  match: (s, r, m) => void (r.test(s) || fails(m)),
  fail: (m) => fails(m ?? "Failed"),
  ifError: (e) => {
    if (e !== null && e !== undefined) throw e;
  },
  throws: (f, m) => {
    try {
      f();
    } catch {
      return;
    }
    fails(typeof m === "string" ? m : "Missing expected exception.");
  },
});

// ----- crypto

const HASHES = ["md5", "rmd160", "sha1", "sha224", "sha256", "sha384", "sha512"];
class Hash extends stream.Transform {
  constructor(name) {
    super({
      transform: (chunk, encoding, done) => (this.update(chunk, encoding), done()),
      flush: (done) => (this.push(this.digest()), done()),
    });
    const plainName = name.toLowerCase().replace(/^sha-/, "sha");
    if (!HASHES.includes(plainName)) throw problem("ERR_OSSL_EVP_UNSUPPORTED", "Digest method not supported");
    this.inner = hash(plainName);
  }
  update(data, encoding) {
    this.inner.update(typeof data === "string" ? Buffer.from(data, encoding) : Buffer.from(data));
    return this;
  }
  digest(encoding) {
    const out = Buffer.from(this.inner.digest());
    return encoding && encoding !== "buffer" ? out.toString(encoding) : out;
  }
}
class Hmac {
  constructor(name, key) {
    const size = /384|512/.test(name) ? 128 : 64;
    let k = Buffer.from(key);
    if (k.length > size) k = new Hash(name).update(k).digest();
    const pad = (n) => Buffer.from(Uint8Array.from({ length: size }, (_, i) => (k[i] ?? 0) ^ n));
    this.name = name;
    this.outer = pad(0x5c);
    this.inner = new Hash(name).update(pad(0x36));
  }
  update(data, encoding) {
    this.inner.update(data, encoding);
    return this;
  }
  digest(encoding) {
    return new Hash(this.name).update(this.outer).update(this.inner.digest()).digest(encoding);
  }
}
const randomFill = (b) => {
  const bytes = new Uint8Array(b.buffer ?? b, b.byteOffset ?? 0, b.byteLength);
  for (let i = 0; i < bytes.length; i += 65536) globalThis.crypto.getRandomValues(bytes.subarray(i, i + 65536));
  return b;
};
const randomUUID = () => {
  const b = randomFill(Buffer.alloc(16));
  b[6] = (b[6] & 15) | 64;
  b[8] = (b[8] & 63) | 128;
  return b.toString("hex").replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
};
// Browsers keep these two from a worker of the sandbox, which belongs to no
// site of https.
const ours = globalThis.crypto;
const lacking = {
  randomUUID,
  subtle: {
    digest: async (name, data) => {
      const bytes = ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
      const sum = new Hash(name.name ?? name).update(bytes).digest();
      return new Uint8Array(sum).buffer;
    },
  },
};
for (const [name, value] of Object.entries(lacking)) {
  if (!ours[name]) Object.defineProperty(ours, name, { value, configurable: true });
}
const crypto = {
  createHash: (name) => new Hash(name),
  createHmac: (name, key) => new Hmac(name, key),
  hash: (name, data, encoding = "hex") => new Hash(name).update(data).digest(encoding),
  Hash, Hmac, randomUUID,
  getHashes: () => HASHES,
  getCiphers: () => [],
  randomFillSync: randomFill,
  randomBytes(size, done) {
    const b = randomFill(Buffer.alloc(size));
    if (!done) return b;
    queueMicrotask(() => done(null, b));
  },
  randomInt(min, max, done) {
    const [low, high] = typeof max === "number" ? [min, max] : [0, min];
    const n = low + Math.floor((randomFill(Buffer.alloc(6)).readUIntBE(0, 6) / 2 ** 48) * (high - low));
    const f = typeof max === "function" ? max : done;
    if (!f) return n;
    queueMicrotask(() => f(null, n));
  },
  timingSafeEqual: (a, b) => a.length === b.length && a.reduce((d, x, i) => d | (x ^ b[i]), 0) === 0,
  webcrypto: ours,
  subtle: ours.subtle,
  getRandomValues: randomFill,
  constants: {},
  createCipheriv: cannot("Encryption"),
  createDecipheriv: cannot("Encryption"),
  createSign: cannot("Signing"),
  createVerify: cannot("Signing"),
  createPublicKey: cannot("Signing"),
  createPrivateKey: cannot("Signing"),
};

// ----- the rest

class AsyncLocalStorage {
  // (without the engine's help it is known until the function returns)
  run(store, f, ...args) {
    const before = this.store;
    this.store = store;
    try {
      return f(...args);
    } finally {
      this.store = before;
    }
  }
  exit(f, ...args) {
    return this.run(undefined, f, ...args);
  }
  getStore() {
    return this.store;
  }
  enterWith(store) {
    this.store = store;
  }
  disable() {
    this.store = undefined;
  }
  static bind = (f) => f;
  static snapshot = () => (f, ...args) => f(...args);
}
class AsyncResource {
  runInAsyncScope(f, self, ...args) {
    return f.apply(self, args);
  }
  emitDestroy() {
    return this;
  }
  asyncId() {
    return 1;
  }
  triggerAsyncId() {
    return 0;
  }
  bind(f) {
    return f;
  }
  static bind = (f) => f;
}

const fileURLToPath = (url) => {
  const u = typeof url === "string" ? new URL(url) : url;
  if (u.protocol !== "file:") throw problem("ERR_INVALID_URL_SCHEME", "The URL must be of scheme file");
  return decodeURIComponent(u.pathname);
};
const url = {
  URL, URLSearchParams, fileURLToPath,
  pathToFileURL: (p) => new URL(encodeURI(path.resolve(p)).replace(/[?#]/g, encodeURIComponent), "file:///"),
  format(u) {
    if (typeof u === "string") return u;
    if (u instanceof URL) return u.href;
    const host = u.host ?? (u.hostname ? u.hostname + (u.port ? `:${u.port}` : "") : "");
    const protocol = u.protocol ? u.protocol.replace(/:?$/, ":") : "";
    const query = u.search ?? (u.query && typeof u.query === "object" ? `?${new URLSearchParams(u.query)}` : "");
    return `${protocol}${host || u.slashes ? "//" : ""}${u.auth ? `${u.auth}@` : ""}${host}${u.pathname ?? ""}${query}${u.hash ?? ""}`;
  },
  parse(text, query) {
    const m = /^([a-z][a-z0-9+.-]*:)?(\/\/([^/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(text) ?? [];
    const [auth, host] = m[3]?.includes("@") ? m[3].split(/@(?=[^@]*$)/) : [null, m[3] ?? null];
    const [, hostname, port] = /^(.*?)(?::(\d+))?$/.exec(host ?? "");
    return {
      protocol: m[1]?.toLowerCase() ?? null, slashes: m[2] ? true : null, auth, host, port: port ?? null,
      hostname: host === null ? null : hostname, hash: m[6] ?? null, search: m[5] ?? null,
      query: query ? Object.fromEntries(new URLSearchParams(m[5] ?? "")) : (m[5]?.slice(1) ?? null),
      pathname: m[4] || null, path: (m[4] ?? "") + (m[5] ?? "") || null, href: text,
    };
  },
  resolve(from, to) {
    const base = new URL(from, "resolve://");
    const u = new URL(to, base);
    return u.protocol === "resolve:" ? u.pathname + u.search + u.hash : u.href;
  },
  domainToASCII: (d) => new URL(`http://${d}`).hostname,
  domainToUnicode: (d) => d,
  urlToHttpOptions: (u) => ({
    protocol: u.protocol, hostname: u.hostname, port: u.port || undefined, path: u.pathname + u.search, href: u.href, hash: u.hash,
    ...(u.username && { auth: `${decodeURIComponent(u.username)}:${decodeURIComponent(u.password)}` }),
  }),
};

/** `new Console(stdout, stderr)`. */
function consoleFor(stdout, stderr) {
  const [out, err] = stdout?.stdout ? [stdout.stdout, stdout.stderr] : [stdout, stderr];
  const print = (to) => (...args) => void to?.write(`${util.format(...args)}\n`);
  const [log, error] = [print(out), print(err ?? out)];
  return Object.assign(Object.create(console), { log, info: log, debug: log, table: log, dir: log, error, warn: error, trace: error });
}

/** All modules, each made when it is first wanted. */
export function makeBuiltins({ disk, process, fetch, loader }) {
  const fs = makeFs(disk, () => process.cwd());
  fs.onConsole = (fd, data) => (fd === 1 ? process.stdout : process.stderr).write(data);
  // (path.resolve of a relative path starts there)
  path.resolve = (...parts) => {
    let out = "";
    for (const p of [...parts].reverse()) {
      if (typeof p !== "string") throw Object.assign(new TypeError('The "path" argument must be of type string.'), { code: "ERR_INVALID_ARG_TYPE" });
      if (p) out = out ? `${p}/${out}` : p;
      if (p.startsWith("/")) break;
    }
    if (!out.startsWith("/")) out = `${process.cwd()}/${out}`;
    const n = path.normalize(out);
    return n.length > 1 && n.endsWith("/") ? n.slice(0, -1) : n;
  };
  const http = makeHttp(fetch);
  const no = (name) => () => {
    const child = new EventEmitter();
    Object.assign(child, {
      pid: undefined, stdin: new Writable({ write: (_c, _e, d) => d() }), stdout: Readable.from([]), stderr: Readable.from([]),
      kill: () => false, ref() {}, unref() {}, send: () => false, disconnect() {}, exitCode: null,
    });
    queueMicrotask(() => {
      child.emit("error", problem("ENOENT", `${name} ENOENT: a browser starts no programs`));
      child.emit("close", -2, null);
    });
    return child;
  };
  const spawned = (command) => no(`spawn ${command}`)();
  const run = (command, ...rest) => {
    const child = spawned(command);
    const done = rest.findLast((a) => typeof a === "function");
    child.once("error", (err) => done?.(err, "", ""));
    return child;
  };
  Object.defineProperty(run, CUSTOM, {
    value: (command) => Promise.reject(problem("ENOENT", `spawn ${command} ENOENT: a browser starts no programs`)),
  });
  const runSync = (command) => {
    throw problem("ENOENT", `spawnSync ${command} ENOENT: a browser starts no programs`);
  };
  const server = () => {
    const s = new EventEmitter();
    s.listen = () => (queueMicrotask(() => s.emit("error", problem("EACCES", "listen EACCES: a browser has no servers"))), s);
    s.close = (done) => (done && queueMicrotask(done), s);
    s.address = () => null;
    s.ref = s.unref = () => s;
    return s;
  };
  class Socket extends stream.Duplex {
    constructor() {
      super({ read() {}, write: (_c, _e, done) => done() });
    }
    connect() {
      queueMicrotask(() => this.destroy(problem("ECONNREFUSED", "connect ECONNREFUSED: a browser has no sockets")));
      return this;
    }
    setTimeout() {
      return this;
    }
    setNoDelay() {
      return this;
    }
    setKeepAlive() {
      return this;
    }
    ref() {
      return this;
    }
    unref() {
      return this;
    }
  }
  const net = {
    Socket, Server: server, createServer: server,
    connect: () => new Socket().connect(), createConnection: () => new Socket().connect(),
    isIP: (s) => (/^\d+(\.\d+){3}$/.test(s) ? 4 : s?.includes(":") ? 6 : 0),
    isIPv4: (s) => /^\d+(\.\d+){3}$/.test(s), isIPv6: (s) => !!s?.includes(":"),
  };
  const os = {
    EOL: "\n", devNull: "/dev/null", constants: { signals: { SIGINT: 2, SIGKILL: 9, SIGTERM: 15 }, errno: {}, priority: {} },
    arch: () => "x64", platform: () => "linux", type: () => "Linux", release: () => "6.0.0", version: () => "browser", machine: () => "x86_64",
    homedir: () => process.env.HOME, tmpdir: () => "/tmp", hostname: () => "browser", endianness: () => "LE", uptime: () => process.uptime(),
    cpus: () => Array.from({ length: Math.min(navigator.hardwareConcurrency || 1, 4) }, () => ({ model: "", speed: 0, times: {} })),
    availableParallelism: () => Math.min(navigator.hardwareConcurrency || 1, 4),
    totalmem: () => 4 * 2 ** 30, freemem: () => 2 * 2 ** 30, loadavg: () => [0, 0, 0], networkInterfaces: () => ({}),
    userInfo: () => ({ username: "user", uid: 1000, gid: 1000, shell: null, homedir: process.env.HOME }),
  };
  const wait = (ms, value, options) =>
    new Promise((ok, fail) => {
      const t = timers.setTimeout(() => ok(value), ms);
      options?.signal?.addEventListener("abort", () => (t.close(), fail(options.signal.reason)), { once: true });
    });
  const timersLater = {
    setTimeout: wait,
    setImmediate: (value) => wait(0, value),
    async *setInterval(ms, value) {
      for (;;) yield await wait(ms, value);
    },
    scheduler: { wait, yield: () => wait(0) },
  };
  const inContext = (code, context, options) => {
    // the names of the context are those of the script
    const names = Object.keys(context ?? {}).filter((n) => /^[\w$]+$/.test(n));
    let work;
    try {
      work = functionOf(names, `return (${code}\n)`);
    } catch {
      work = functionOf(names, code);
    }
    void options;
    return work(...names.map((n) => context[n]));
  };
  class Script {
    constructor(code) {
      this.code = code;
      functionOf([], code);
    }
    runInThisContext() {
      return (0, eval)(this.code);
    }
    runInContext(context) {
      return inContext(this.code, context);
    }
    runInNewContext(context) {
      return inContext(this.code, context);
    }
  }
  const lineReader = ({ input }) => {
    const r = new EventEmitter();
    const decoder = new StringDecoder("utf8");
    let rest = "";
    input?.on("data", (chunk) => {
      const lines = (rest + (typeof chunk === "string" ? chunk : decoder.write(chunk))).split(/\r?\n/);
      rest = lines.pop();
      for (const l of lines) r.emit("line", l);
    });
    input?.on("end", () => (rest && r.emit("line", rest), r.emit("close")));
    r.close = () => r.emit("close");
    r.setPrompt = r.prompt = r.write = r.pause = r.resume = () => r;
    r.question = (_, done) => r.once("line", done);
    r[Symbol.asyncIterator] = async function* () {
      const ended = new AbortController();
      r.once("close", () => ended.abort());
      for await (const [line] of onEach(r, "line", { signal: ended.signal })) yield line;
    };
    return r;
  };
  const Module = Object.assign(function Module() {}, {
    createRequire: (from) => {
      const at = String(from).startsWith("file:") ? fileURLToPath(from) : String(from);
      return loader().requireOf(at.endsWith("/") ? `${at}_` : at);
    },
    builtinModules: [], isBuiltin: (name) => loader().builtin(name) !== undefined,
    register() {}, registerHooks() {}, enableCompileCache() {}, findPackageJSON: () => undefined, syncBuiltinESMExports() {},
    _extensions: {}, _nodeModulePaths: () => [], _resolveFilename: (r, m) => loader().resolve(r, m?.filename ?? "/_"),
    _load: (r, m) => loader().requireOf(m?.filename ?? "/_")(r),
  });
  Module.Module = Module;
  Module._cache = {};
  const query = {
    parse: (s) => {
      const out = Object.create(null);
      for (const [k, v] of new URLSearchParams(s)) out[k] = k in out ? [out[k], v].flat() : v;
      return out;
    },
    stringify: (o) => new URLSearchParams(Object.entries(o ?? {}).flatMap(([k, v]) => [v].flat().map((x) => [k, String(x)]))).toString(),
    escape: encodeURIComponent, unescape: decodeURIComponent,
  };
  query.decode = query.parse;
  query.encode = query.stringify;
  const channel = () => ({ hasSubscribers: false, publish() {}, subscribe() {}, unsubscribe() {}, runStores: (_, f) => f() });
  const perf = globalThis.performance;
  const unpacking = (name) => ({ [name]: cannot("zlib"), [`${name}Sync`]: cannot("zlib") });

  const all = {
    fs: () => fs, "fs/promises": () => fs.promises,
    path: () => path, "path/posix": () => path, "path/win32": () => path.win32,
    util: () => util, "util/types": () => util.types, sys: () => util,
    events: () => EventEmitter, buffer: () => buffer, string_decoder: () => ({ StringDecoder }),
    stream: () => stream, "stream/promises": () => stream.promises, "stream/web": () => web,
    "stream/consumers": () => {
      const bytes = async (s) => {
        const parts = [];
        for await (const c of s) parts.push(Buffer.from(c));
        return Buffer.concat(parts);
      };
      const text = async (s) => (await bytes(s)).toString();
      return { buffer: bytes, text, json: async (s) => JSON.parse(await text(s)), arrayBuffer: async (s) => (await bytes(s)).buffer };
    },
    assert: () => assert, "assert/strict": () => assert,
    crypto: () => crypto, os: () => os, url: () => url, querystring: () => query, process: () => process,
    timers: () => ({ ...timers, promises: timersLater }), "timers/promises": () => timersLater,
    module: () => Module,
    child_process: () => ({
      spawn: spawned, fork: spawned, exec: run, execFile: run, execSync: runSync, execFileSync: runSync, ChildProcess: EventEmitter,
      spawnSync: (command) => ({
        pid: 0, status: null, signal: null, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0), output: [],
        error: problem("ENOENT", `spawnSync ${command} ENOENT: a browser starts no programs`),
      }),
    }),
    worker_threads: () => ({
      isMainThread: true, parentPort: null, workerData: null, threadId: 0, resourceLimits: {}, SHARE_ENV: Symbol("SHARE_ENV"),
      MessageChannel, MessagePort, BroadcastChannel: undefined, Worker: class {
        constructor() {
          cannot("A thread")();
        }
      },
    }),
    net: () => net, tls: () => ({ ...net, connect: net.connect, createSecureContext: () => ({}), rootCertificates: [] }),
    http: () => http, https: () => http, http2: () => ({ constants: {}, connect: cannot("HTTP/2"), createServer: server, createSecureServer: server }),
    dns: () => ({ lookup: (_h, ...a) => a.at(-1)(problem("ENOTFOUND", "a browser has no DNS")), promises: { lookup: cannot("DNS") }, setDefaultResultOrder() {} }),
    dgram: () => ({ createSocket: cannot("UDP") }),
    zlib: () => ({
      constants: {}, ...unpacking("gzip"), ...unpacking("gunzip"), ...unpacking("inflate"), ...unpacking("deflate"),
      ...unpacking("inflateRaw"), ...unpacking("deflateRaw"), ...unpacking("brotliCompress"), ...unpacking("brotliDecompress"), ...unpacking("unzip"),
      createGunzip: cannot("zlib"), createInflate: cannot("zlib"), createGzip: cannot("zlib"), createDeflate: cannot("zlib"),
      createBrotliDecompress: cannot("zlib"), createUnzip: cannot("zlib"), createInflateRaw: cannot("zlib"),
    }),
    tty: () => ({ isatty: () => false, ReadStream: Readable, WriteStream: Writable }),
    readline: () => ({ createInterface: lineReader, clearLine: () => true, cursorTo: () => true, moveCursor: () => true, emitKeypressEvents() {}, Interface: EventEmitter }),
    "readline/promises": () => ({ createInterface: lineReader }),
    perf_hooks: () => ({
      performance: perf, PerformanceObserver: class {
        observe() {}
        disconnect() {}
      }, monitorEventLoopDelay: () => ({ enable() {}, disable() {}, mean: 0, max: 0, min: 0, percentile: () => 0 }), constants: {}, createHistogram: () => ({}),
    }),
    async_hooks: () => ({
      AsyncLocalStorage, AsyncResource, executionAsyncId: () => 1, triggerAsyncId: () => 0, executionAsyncResource: () => ({}),
      createHook: () => ({ enable() {}, disable() {} }),
    }),
    vm: () => ({
      Script, createContext: (c = {}) => c, isContext: () => true, runInThisContext: (code) => (0, eval)(code),
      runInContext: inContext, runInNewContext: inContext,
      compileFunction: (code, params = []) => functionOf(params, code),
    }),
    v8: () => ({
      setFlagsFromString() {}, getHeapStatistics: () => ({ heap_size_limit: 2 ** 31, total_heap_size: 1e8, used_heap_size: 5e7 }),
      startupSnapshot: { isBuildingSnapshot: () => false }, serialize: cannot("v8.serialize"), deserialize: cannot("v8.deserialize"),
    }),
    console: () => Object.assign(Object.create(console), { Console: consoleFor, default: console }),
    inspector: () => ({ url: () => undefined, open() {}, close() {}, Session: cannot("The inspector") }),
    diagnostics_channel: () => ({ channel, hasSubscribers: () => false, subscribe() {}, unsubscribe() {}, tracingChannel: channel }),
    constants: () => ({ ...fs.constants, ...os.constants.signals }),
    punycode: () => ({ toASCII: url.domainToASCII, toUnicode: url.domainToUnicode, encode: cannot("punycode"), decode: cannot("punycode") }),
    cluster: () => ({ isMaster: true, isPrimary: true, isWorker: false, fork: cannot("A process") }),
    trace_events: () => ({ createTracing: () => ({ enable() {}, disable() {} }), getEnabledCategories: () => "" }),
  };
  Module.builtinModules = Object.keys(all);
  process.getBuiltinModule = (name) => loader().builtin(name)?.value;
  return all;
}
