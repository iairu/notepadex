// Runs the code of one extension (extension.wasm, a WebAssembly component
// against Zed's WIT, any API version from 0.0.1 to 0.8.0).
//
// The functions an extension calls answer at once in its world: it asks for a
// download and has the file when the call returns. A browser answers later.
// So when an answer is not there yet, the call is broken off, what it wrote
// is taken back, and when the answer has arrived the call is made once more,
// on a new instance, which then finds the answer waiting. What an extension
// keeps in its variables from one call to the next can get lost that way;
// its files do not.

import { Disk, Keeper, normal, unpack } from "./disk.mjs";
import { failure, wasi } from "./wasi.mjs";
import { extract } from "./archive.mjs";
import { install } from "./npm.mjs";
import { functionOf } from "./evaluate.mjs";

/** The most memory of an extension (limits.rs). */
const MEMORY = 512 * 1024 * 1024;
/** A call that asks for more than this goes in circles. */
const MOST_QUESTIONS = 500;

class NotYet {
  constructor(key, ask) {
    this.key = key;
    this.ask = ask;
  }
}

const message = (err) => String(err?.message ?? err);

/** Where Node.js is said to be; what "runs" there is node/main.mjs. */
export const NODE = "/usr/bin/node";

export class Extension {
  /**
   * `transpile(bytes)` gives the files of jco; `broker(op, ...args)` asks the
   * app (page.mjs) and resolves to its answer.
   */
  constructor({ id, wasm, units, transpile, broker }) {
    this.home = `/.notepadex/work/${id}`;
    this.broker = broker;
    this.disk = new Disk();
    this.disk.makeFolder(this.home, true);
    for (const unit of units ?? []) unpack(this.disk, this.home, unit);
    this.disk.writable = [this.home];
    this.keeper = new Keeper(this.disk, this.home);
    this.keeper.known();
    this.transpile = transpile;
    this.wasm = wasm;
    this.settings = {};
    this.instance = null;
    this.answers = new Map();
    this.queue = Promise.resolve();
  }

  /** The functions of the extension: `name` as jco writes it. */
  call(name, args, settings) {
    const now = this.queue.then(() => this.#call(name, args, settings));
    this.queue = now.catch(() => {});
    return now;
  }

  async #compile() {
    const files = await this.transpile(this.wasm);
    const [, major, , minor, , patch] = files.api;
    this.api = major * 1e6 + minor * 1e3 + patch;
    this.wasm = undefined;
    const modules = new Map();
    for (const [name, bytes] of Object.entries(files)) {
      if (name.endsWith(".wasm")) modules.set(name, await WebAssembly.compile(bytes));
    }
    const source = new TextDecoder().decode(files["ext.js"]);
    // the module has no imports, and one export that matters
    const code = source.replace(/^export (?=(async )?function |const |let |class )/gm, "").replace(/^export \{[^}]*\};?$/gm, "");
    this.start = functionOf([], `${code}\nreturn instantiate;`)();
    this.module = (name) => modules.get(name);
  }

  #instantiate() {
    this.memories = [];
    const core = (module, imports) => {
      const instance = new WebAssembly.Instance(module, imports);
      for (const e of Object.values(instance.exports)) {
        if (e instanceof WebAssembly.Memory) this.memories.push(e);
      }
      return instance;
    };
    const print = (text) => this.broker("log", text).catch(() => {});
    const imports = { ...wasi(this.disk, this.home, print), ...this.#host() };
    const instance = this.start(this.module, imports, core);
    instance.initExtension?.();
    return instance;
  }

  async #call(name, args, settings) {
    if (!this.start) await this.#compile();
    this.settings = settings ?? {};
    this.answers.clear();
    try {
      for (let asked = 0; ; asked++) {
        this.disk.begin();
        try {
          this.instance ??= this.#instantiate();
          if (typeof this.instance[name] !== "function") {
            this.disk.commit();
            return { missing: true };
          }
          this.turn = new Map();
          const value = this.instance[name](...args.map((a) => this.#argument(a)));
          this.disk.commit();
          if (this.memories.reduce((n, m) => n + m.buffer.byteLength, 0) > MEMORY) this.instance = null;
          return { value };
        } catch (err) {
          // (an error that the extension returned leaves it as it was)
          if (err && Object.hasOwn(err, "payload") && !this.waiting) {
            this.disk.commit();
            return { error: message(err.payload) };
          }
          this.instance = null;
          this.disk.rollback();
          const w = this.waiting;
          this.waiting = undefined;
          if (!w) throw err;
          if (asked >= MOST_QUESTIONS) throw new Error("the extension does not stop asking");
          this.answers.set(w.key, await w.ask().then((ok) => ({ ok }), (err) => ({ err: message(err) })));
        }
      }
    } finally {
      this.answers.clear();
      const changed = this.keeper.changed();
      if (changed.length) await this.broker("store", changed);
    }
  }

  // The answer to a question the app has to be asked. `apply` puts what came
  // on the disk, in every run of the call.
  #wait(op, args, ask, apply = (v) => v) {
    // the same question again in one call is another one: it may poll
    const plain = JSON.stringify([op, args], (_, v) => (v instanceof Uint8Array ? [...v] : v));
    const n = this.turn?.get(plain) ?? 0;
    this.turn?.set(plain, n + 1);
    const key = `${n} ${plain}`;
    const answer = this.answers.get(key);
    if (!answer) {
      this.waiting = new NotYet(key, ask);
      throw new Error("waiting for the app");
    }
    if (answer.err !== undefined) throw failure(answer.err);
    return apply(answer.ok);
  }

  #ask(op, ...args) {
    return this.#wait(op, args, () => this.broker(op, ...args));
  }

  #place(files, at) {
    for (const [path, bytes] of files) this.disk.place(`${at}/${path}`, bytes, Date.now());
  }

  #own(path) {
    const full = normal(path.startsWith("/") ? path : `${this.home}/${path}`);
    if (!full.startsWith(this.home + "/")) throw failure(`cannot write to path "${path}"`);
    return full;
  }

  #argument(a) {
    // (a record before 0.0.6)
    if (a?.$server) return this.api < 6 ? { name: a.$server, languageName: a.$language } : a.$server;
    if (a?.$worktree) return new this.Worktree(a.$worktree);
    if (a?.$project) return new this.Project(a.$project);
    return a;
  }

  #host() {
    const ext = this;
    class Worktree {
      constructor(root) {
        this.root = root;
      }
      id() {
        return 1n;
      }
      rootPath() {
        return this.root;
      }
      readTextFile(path) {
        return ext.#ask("readFile", this.root, path);
      }
      // a browser has no programs, and no variables of a shell
      which() {
        return undefined;
      }
      shellEnv() {
        return [];
      }
    }
    class Project {
      worktreeIds() {
        return new BigUint64Array([1n]);
      }
    }
    class KeyValueStore {
      insert() {}
    }
    Object.assign(this, { Worktree, Project });

    const release = (repo, options) => ext.#ask("githubLatest", repo, options);
    const fetched = (request) => {
      const follow = request.redirectPolicy?.tag !== "no-follow";
      const { method, url, headers, body } = request;
      return ext.#ask("fetch", { method: (method ?? "get").toUpperCase(), url, headers, body, follow });
    };
    class HttpResponseStream {
      nextChunk() {
        const rest = this.body;
        if (!rest?.length) return undefined;
        this.body = rest.subarray(65536);
        return rest.slice(0, 65536);
      }
    }
    const nodejs = {
      nodeBinaryPath: () => NODE,
      npmPackageLatestVersion: (name) => ext.#ask("npmLatest", name),
      npmPackageInstalledVersion(name) {
        const file = `${ext.home}/node_modules/${name}/package.json`;
        if (ext.disk.kind(file) !== "file") return undefined;
        try {
          return JSON.parse(ext.disk.readText(file)).version;
        } catch (err) {
          throw failure(message(err));
        }
      },
      npmInstallPackage: (name, version) =>
        ext.#wait(
          "npm",
          [name, version],
          async () => {
            await ext.broker("npmAllow", name, version);
            return install(name, version, ext.disk, `${ext.home}/node_modules`, ext.broker);
          },
          ({ folders, files }) => {
            for (const f of folders) {
              if (ext.disk.kind(`${ext.home}/node_modules/${f}`)) {
                ext.disk.removeFolder(`${ext.home}/node_modules/${f}`, true);
              }
            }
            ext.#place(files, `${ext.home}/node_modules`);
          },
        ),
    };
    const downloadFile = (url, path, type) => {
      const at = ext.#own(path);
      ext.#wait("download", [url, type], async () => extract(type, await ext.broker("download", url)), (files) => {
        if (files.length === 1 && files[0][0] === "") ext.disk.place(at, files[0][1], Date.now());
        else {
          ext.disk.makeFolder(at, true);
          ext.#place(files, at);
        }
      });
    };
    const currentPlatform = () => ["linux", "x8664"];
    const http = {
      HttpResponseStream,
      fetch: ({ redirectPolicy, ...r }) => {
        const { headers, body } = fetched({ ...r, redirectPolicy: redirectPolicy ?? { tag: "follow-all" } });
        return { headers, body };
      },
      fetchStream: (r) => Object.assign(new HttpResponseStream(), { body: fetched(r).body }),
    };
    const setStatus = (server, status) => {
      ext.broker("status", server, status.tag, status.val).catch(() => {});
    };
    const only = (f) => ({ default: f });
    return {
      worktree: only(Worktree),
      project: only(Project),
      "key-value-store": only(KeyValueStore),
      "get-settings": only((_place, category, key) => settingsFor(ext.settings, category, key)),
      "download-file": only(downloadFile),
      "make-file-executable": only((path) => void ext.#own(path)),
      "set-language-server-installation-status": only(setStatus),
      // where the first versions of the API had them
      "current-platform": only(currentPlatform),
      "latest-github-release": only(release),
      "node-binary-path": only(nodejs.nodeBinaryPath),
      "npm-package-latest-version": only(nodejs.npmPackageLatestVersion),
      "npm-package-installed-version": only(nodejs.npmPackageInstalledVersion),
      "npm-install-package": only(nodejs.npmInstallPackage),
      "zed:extension/nodejs": nodejs,
      "zed:extension/platform": { currentPlatform },
      "zed:extension/github": {
        latestGithubRelease: release,
        githubReleaseByTagName: (repo, tag) => ext.#ask("githubTag", repo, tag),
      },
      "zed:extension/http-client": http,
      "zed:extension/process": {
        runCommand: ({ command }) => {
          throw failure(`the web app cannot run ${command}: that needs the desktop program`);
        },
      },
      "zed:extension/dap": {
        resolveTcpTemplate: () => {
          throw failure("debuggers need the desktop program");
        },
      },
      "zed:extension/lsp": {},
      "zed:extension/slash-command": {},
      "zed:extension/context-server": {},
      "zed:extension/common": {},
    };
  }
}

/** `get-settings`, as wit/since_v0_8_0.rs answers it. */
export function settingsFor(all, category, key) {
  const entry = (section) => (key === undefined ? undefined : all?.[section]?.[key]) ?? {};
  const command = (c) => {
    if (c === undefined || c === null || typeof c !== "object") return null;
    return { path: c.path ?? null, arguments: c.arguments ?? null, env: c.env ?? null };
  };
  switch (category) {
    case "language": {
      const l = entry("languages");
      return JSON.stringify({
        tab_size: Number.isInteger(l.tab_size) && l.tab_size > 0 ? l.tab_size : 4,
        hard_tabs: l.hard_tabs === true,
        preferred_line_length: Number.isInteger(l.preferred_line_length) ? l.preferred_line_length : 80,
      });
    }
    case "lsp": {
      const l = entry("lsp");
      return JSON.stringify({
        binary: command(l.binary),
        initialization_options: l.initialization_options ?? null,
        settings: l.settings ?? null,
      });
    }
    case "context_servers": {
      const c = entry("context_servers");
      return JSON.stringify({ command: command(c.command), settings: c.settings ?? null });
    }
    default:
      throw failure(`Unknown settings category: ${category}`);
  }
}
