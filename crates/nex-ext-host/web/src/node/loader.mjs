// Finds and runs the modules of npm packages as Node.js does: CommonJS, and
// ES modules, which are turned into CommonJS when they are loaded.

import { transform } from "sucrase";
import { init as lexerReady, parse } from "es-module-lexer";
import { normal } from "../disk.mjs";
import { functionOf } from "../evaluate.mjs";

const parentOf = (path) => path.slice(0, path.lastIndexOf("/")) || "/";
const urlOf = (path) => new URL(encodeURI(path).replace(/[?#]/g, encodeURIComponent), "file:///").href;
const pathOf = (url) => decodeURIComponent(new URL(url).pathname);

const problem = (code, text) => Object.assign(new Error(text), { code });
const at = (err, path) => (err instanceof SyntaxError && !err.message.includes(path) && (err.message += ` (${path})`), err);
const missing = (request, from) => problem("MODULE_NOT_FOUND", `Cannot find module '${request}'\nRequire stack:\n- ${from}`);

const REQUIRE = ["node", "require", "module-sync", "default"];
const CJS = ["exports", "require", "module", "__filename", "__dirname"];
// build.mjs has Sucrase write these
const ESM = ["__exports", "__require"];
const IMPORT = ["node", "import", "module-sync", "default"];

export class Loader {
  /** `builtins`: the modules of Node.js by name, each made by a function. */
  constructor(disk, builtins, globals) {
    this.disk = disk;
    this.builtins = builtins;
    this.globals = globals;
    this.made = new Map();
    this.cache = Object.create(null);
    this.packages = new Map();
    this.namespaces = new WeakMap();
    this.main = undefined;
  }

  static ready = lexerReady;

  // ----- finding

  builtin(name) {
    const plain = name.startsWith("node:") ? name.slice(5) : name;
    if (!Object.hasOwn(this.builtins, plain)) return undefined;
    if (!this.made.has(plain)) this.made.set(plain, this.builtins[plain]());
    return { value: this.made.get(plain) };
  }

  #file(path) {
    return this.disk.kind(path) === "file";
  }

  package(folder) {
    if (!this.packages.has(folder)) {
      let json = null;
      try {
        if (this.#file(`${folder}/package.json`)) json = JSON.parse(this.disk.readText(`${folder}/package.json`));
      } catch {
        // one that cannot be read says nothing
      }
      this.packages.set(folder, json);
    }
    return this.packages.get(folder);
  }

  // The nearest package.json around `path`.
  #around(path) {
    for (let dir = parentOf(path); ; dir = parentOf(dir)) {
      const json = this.package(dir);
      if (json) return { dir, json };
      if (dir === "/" || dir.endsWith("/node_modules")) return null;
    }
  }

  #asFile(path) {
    if (this.#file(path)) return path;
    for (const e of [".js", ".json", ".cjs", ".mjs"]) if (this.#file(path + e)) return path + e;
    return null;
  }

  #asFolder(path) {
    if (this.disk.kind(path) !== "folder") return null;
    const main = this.package(path)?.main;
    if (typeof main === "string") {
      const at = normal(`${path}/${main}`);
      const found = this.#asFile(at) ?? this.#asFile(`${at}/index`);
      if (found) return found;
    }
    return this.#asFile(`${path}/index`);
  }

  // What an entry of "exports" or "imports" says under `conditions`.
  #target(entry, conditions, star) {
    if (typeof entry === "string") return star === undefined ? entry : entry.replaceAll("*", star);
    if (Array.isArray(entry)) {
      for (const e of entry) {
        const t = this.#target(e, conditions, star);
        if (t) return t;
      }
      return null;
    }
    if (entry && typeof entry === "object") {
      for (const [key, value] of Object.entries(entry)) {
        if (!conditions.includes(key)) continue;
        const t = this.#target(value, conditions, star);
        if (t !== undefined) return t;
      }
      return undefined;
    }
    return entry;
  }

  #mapped(map, key, conditions) {
    if (Object.hasOwn(map, key) && !key.includes("*")) return this.#target(map[key], conditions);
    let best;
    for (const pattern of Object.keys(map)) {
      const [before, after] = pattern.split("*");
      if (after === undefined || !key.startsWith(before) || !key.endsWith(after)) continue;
      if (key.length < pattern.length || (best && best.before.length >= before.length)) continue;
      best = { pattern, before, star: key.slice(before.length, key.length - after.length) };
    }
    return best && this.#target(map[best.pattern], conditions, best.star);
  }

  #exported(dir, json, rest, conditions, request) {
    let map = json.exports;
    if (typeof map !== "object" || Array.isArray(map) || !Object.keys(map).some((k) => k.startsWith("."))) map = { ".": map };
    const target = this.#mapped(map, rest ? `./${rest}` : ".", conditions);
    if (!target) throw problem("ERR_PACKAGE_PATH_NOT_EXPORTED", `Package subpath './${rest}' is not defined by "exports" in ${dir}/package.json (${request})`);
    return normal(`${dir}/${target}`);
  }

  /** The path of the module, or `{ builtin }`. */
  resolve(request, from, conditions = REQUIRE) {
    if (this.builtin(request)) return { builtin: request };
    if (request.startsWith("node:")) throw problem("ERR_UNKNOWN_BUILTIN_MODULE", `No such built-in module: ${request}`);
    let name = request;
    if (name.startsWith("file:")) name = pathOf(name);
    if (/^(\.\.?(\/|$)|\/)/.test(name)) {
      const at = normal(name.startsWith("/") ? name : `${parentOf(from)}/${name}`);
      const found = (name.endsWith("/") ? null : this.#asFile(at)) ?? this.#asFolder(at);
      if (!found) throw missing(request, from);
      return found;
    }
    if (name.startsWith("#")) {
      const around = this.#around(from);
      const target = around && this.#mapped(around.json.imports ?? {}, name, conditions);
      if (!target) throw missing(request, from);
      return target.startsWith("./") ? normal(`${around.dir}/${target}`) : this.resolve(target, from, conditions);
    }
    const parts = name.split("/");
    const pkg = parts.splice(0, name.startsWith("@") ? 2 : 1).join("/");
    const rest = parts.join("/");
    const own = this.#around(from);
    if (own?.json.name === pkg && own.json.exports) return this.#exported(own.dir, own.json, rest, conditions, request);
    for (let dir = parentOf(from); ; dir = parentOf(dir)) {
      if (!dir.endsWith("/node_modules")) {
        const at = `${dir === "/" ? "" : dir}/node_modules/${pkg}`;
        if (this.disk.kind(at) === "folder") {
          const json = this.package(at);
          if (json?.exports) return this.#exported(at, json, rest, conditions, request);
          const inner = rest ? normal(`${at}/${rest}`) : at;
          const found = (rest ? this.#asFile(inner) : null) ?? this.#asFolder(inner);
          if (found) return found;
        }
      }
      if (dir === "/") throw missing(request, from);
    }
  }

  // ----- running

  #isEsm(path) {
    if (path.endsWith(".mjs")) return true;
    if (!path.endsWith(".js")) return false;
    return this.#around(path)?.json.type === "module";
  }

  /** `require` of the module at `path`; one of an ES module takes and gives modules of Node's `import`. */
  requireOf(path) {
    const module = this.cache[path];
    const require = (request) => {
      if (typeof request !== "string") throw problem("ERR_INVALID_ARG_TYPE", 'The "id" argument must be of type string');
      const found = this.resolve(request, path);
      return found.builtin ? this.builtin(found.builtin).value : this.#required(this.load(found, module));
    };
    require.resolve = (request, options) => {
      let error;
      for (const base of options?.paths ?? [parentOf(path)]) {
        try {
          const found = this.resolve(request, `${base}/_`);
          return found.builtin ?? found;
        } catch (err) {
          error = err;
        }
      }
      throw error;
    };
    require.resolve.paths = () => this.#folders(path);
    require.cache = this.cache;
    require.main = this.main;
    require.extensions = { ".js": () => {}, ".json": () => {}, ".node": () => {} };
    return require;
  }

  #folders(path) {
    const out = [];
    for (let dir = parentOf(path); ; dir = parentOf(dir)) {
      if (!dir.endsWith("/node_modules")) out.push(`${dir === "/" ? "" : dir}/node_modules`);
      if (dir === "/") return out;
    }
  }

  // What `import` gives of a CommonJS module: all of it as the default, and
  // its properties by name, also those that come later.
  #namespace(exports) {
    if (exports === null || (typeof exports !== "object" && typeof exports !== "function")) {
      return { __esModule: true, default: exports };
    }
    let ns = this.namespaces.get(exports);
    if (ns) return ns;
    const names = () => [...new Set(["default", "__esModule", ...Object.keys(exports)])];
    const get = (key) => (key === "default" ? exports : key === "__esModule" ? true : exports[key]);
    ns = new Proxy({}, {
      get: (_, key) => get(key),
      has: (_, key) => key === "default" || key === "__esModule" || key in exports,
      ownKeys: names,
      getOwnPropertyDescriptor: (_, key) =>
        names().includes(key) ? { value: get(key), enumerable: key !== "__esModule", configurable: true } : undefined,
    });
    this.namespaces.set(exports, ns);
    return ns;
  }

  /** `import` of `request` in the module at `path`. */
  importFrom(request, path) {
    const found = this.resolve(String(request), path, IMPORT);
    if (found.builtin) return this.#namespace(this.builtin(found.builtin).value);
    const module = this.load(found, this.cache[path]);
    return module.esm ? module.exports : this.#namespace(module.exports);
  }

  /** `import()`, which waits for a module that waits itself. */
  async importLater(request, path) {
    const ns = this.importFrom(request, path);
    const found = this.resolve(String(request), path, IMPORT);
    if (!found.builtin) await this.cache[found]?.pending;
    return ns;
  }

  load(path, parent) {
    const known = this.cache[path];
    if (known) return known;
    const module = {
      id: path, path: parentOf(path), filename: path, exports: {}, loaded: false, children: [], parent,
      paths: this.#folders(path),
    };
    this.cache[path] = module;
    this.main ??= module;
    module.require = this.requireOf(path);
    try {
      if (path.endsWith(".json")) module.exports = JSON.parse(this.disk.readText(path).replace(/^\uFEFF/, ""));
      else if (path.endsWith(".node")) {
        throw problem("ERR_DLOPEN_FAILED", `${path} is a program for one system, which the browser cannot run`);
      } else this.#run(module, path);
      module.loaded = true;
    } catch (err) {
      delete this.cache[path];
      throw at(err, path);
    }
    return module;
  }

  #run(module, path) {
    let text = this.disk.readText(path).replace(/^\uFEFF/, "").replace(/^#!.*/, "");
    let esm = this.#isEsm(path);
    let work;
    if (!esm) {
      try {
        work = this.#compile(this.#imports(text, path), path, false);
      } catch (err) {
        // (Node also looks whether a file without a type is an ES module)
        if (!(err instanceof SyntaxError) || !/^\s*(import|export)\b/m.test(text)) throw err;
        esm = true;
      }
    }
    module.esm = esm;
    const meta = {
      url: urlOf(path),
      filename: path,
      dirname: parentOf(path),
      main: this.main === module,
      resolve: (request) => {
        const found = this.resolve(request, path, IMPORT);
        return found.builtin ? `node:${found.builtin.replace(/^node:/, "")}` : urlOf(found);
      },
    };
    const later = (request) => this.importLater(request, path);
    if (!esm) {
      work.call(module.exports, module.exports, module.require, module, path, parentOf(path), later, meta);
      return;
    }
    // __esModule is there before the module has run: another may go around
    Object.defineProperty(module.exports, "__esModule", { value: true });
    text = text.replace(/\bexport\s*\{\s*([\w$]+)\s+as\s+(["'])module\.exports\2\s*,?\s*\}/g, '__exports["module.exports"] = $1');
    const source = text;
    text = transform(this.#imports(text, path), {
      transforms: ["imports"],
      production: true,
      disableESTransforms: true,
      keepUnusedImports: true,
      preserveDynamicImport: true,
      filePath: path,
    }).code;
    const require = (request) => this.importFrom(request, path);
    // What it imports runs first, also what waits for something (a top-level
    // `await`): then this one waits too.
    const waits = this.#imported(source, path);
    // (names that an ES module does not have, and may give to something else)
    const args = [module.exports, require, later, meta];
    let isAsync = false;
    try {
      work = this.#compile(text, path, false, ESM);
    } catch (err) {
      if (!(err instanceof SyntaxError) || !/\bawait\b/.test(text)) throw err;
      work = this.#compile(text, path, true, ESM);
      isAsync = true;
    }
    if (waits.length) module.pending = Promise.all(waits).then(() => work.apply(undefined, args));
    else {
      const done = work.apply(undefined, args);
      if (isAsync) module.pending = done;
    }
    module.pending?.catch(() => {});
  }

  // Loads what an ES module imports; the promises of those that wait.
  #imported(text, path) {
    const waits = [];
    for (const { n, d } of parse(text, path)[0]) {
      if (d !== -1 || n === undefined) continue;
      const found = this.resolve(n, path, IMPORT);
      if (found.builtin) continue;
      const { pending } = this.load(found, this.cache[path]);
      if (pending) waits.push(pending);
    }
    return waits;
  }

  // What `require` gives of an ES module.
  #required(module) {
    const name = "module.exports";
    return module.esm && Object.hasOwn(module.exports, name) ? module.exports[name] : module.exports;
  }

  // `import()` and `import.meta` go to functions of the loader.
  #imports(text, path) {
    if (!/\bimport\s*(\(|\.\s*meta|\/)/.test(text)) return text;
    let found;
    try {
      [found] = parse(text, path);
    } catch {
      return text;
    }
    let out = "";
    let at = 0;
    for (const i of found) {
      if (i.d === -2) {
        out += `${text.slice(at, i.ss)}__meta`;
        at = i.se;
      } else if (i.d > -1) {
        // from "import" to its bracket
        out += `${text.slice(at, i.ss)}__later`;
        at = i.d;
      }
    }
    return out + text.slice(at);
  }

  #compile(text, path, isAsync, names = CJS) {
    // Two functions: a module may have a variable called `process`.
    const strict = names === ESM ? '"use strict";' : "";
    const all = [...names, "__later", "__meta"].join(",");
    const code = `return (${isAsync ? "async " : ""}function (${all}) {${strict}${text}\n})\n//# sourceURL=${path}`;
    return functionOf(this.globals.names, code)(...this.globals.values);
  }

  /** Runs the program at `path`. */
  async start(path) {
    const found = this.#asFile(path) ?? this.#asFolder(path);
    if (!found) throw missing(path, "/");
    const module = this.load(found);
    await module.pending;
  }
}
