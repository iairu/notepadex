// Bundles the language servers of the web app into one file each.
//
//   node build.mjs <output folder>
//
// website/build-app.sh runs it after `npm ci`. The names are the scripts in
// crates/nex-lsp/src/servers.rs (WEB_WORKERS).

import { build } from "esbuild";
import { fileURLToPath } from "node:url";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const src = fileURLToPath(new URL("src/", import.meta.url));
const MODULES = fileURLToPath(new URL("node_modules/", import.meta.url));

export const SERVERS = [
  "json", "css", "html", "toml", "yaml", "typescript", "python", "ruff", "dockerfile", "markdown", "graphql",
  "vue", "svelte", "astro", "syntax", "code"];
/** Servers written for Node.js: it is played by src/node/. */
const NODE_SERVERS = ["bash", "prisma", "elm"];
/** Servers whose packages wait for something (WebAssembly) before their modules are ready. */
const WAITING_SERVERS = ["xml"];
export const ALL = [...SERVERS, ...NODE_SERVERS, ...WAITING_SERVERS];

// The declarations of the language and the browser, which the TypeScript
// compiler reads from its folder, as one module; and nothing in place of the
// modules of Node.js that the compiler uses when it runs there.
const typescript = {
  name: "typescript",
  setup({ onLoad, onResolve }) {
    onResolve({ filter: /^nex:typescript-libraries$/ }, () => ({ path: "libraries", namespace: "nex" }));
    onLoad({ filter: /^libraries$/, namespace: "nex" }, () => {
      const folder = dirname(fileURLToPath(import.meta.resolve("typescript")));
      const names = readdirSync(folder).filter((n) => /^lib\..*\.?d\.ts$/.test(n));
      const imports = names.map((n, i) => `import l${i} from ${JSON.stringify(join(folder, n))};`);
      const entries = names.map((n, i) => `${JSON.stringify(n)}: l${i}`);
      return {
        contents: `${imports.join("\n")}\nexport default { ${entries.join(", ")} };`,
        loader: "js",
        resolveDir: folder,
      };
    });
    // what Vue's templates are checked with
    onResolve({ filter: /^nex:vue-types$/ }, () => ({ path: "vue-types", namespace: "nex" }));
    onLoad({ filter: /^vue-types$/, namespace: "nex" }, () => {
      const folder = join(MODULES, "@vue/language-core/types");
      const files = readdirSync(folder).filter((n) => n.endsWith(".d.ts"));
      return { contents: JSON.stringify(Object.fromEntries(files.map((n) => [n, readFileSync(join(folder, n), "utf8")]))), loader: "json" };
    });
    onLoad({ filter: /[\\/]svelte2tsx[\\/][^\\/]*\.d\.ts$/ }, ({ path }) => ({ contents: readFileSync(path, "utf8"), loader: "text" }));
    onLoad({ filter: /[\\/]lib\.[^\\/]*\.ts$/ }, ({ path }) => ({
      // without the license at the top of each: the compiler's own is kept
      contents: readFileSync(path, "utf8").replace(/^\/\*![^]*?\*\/\s*/, ""),
      loader: "text",
    }));
    onResolve({ filter: /^(node:)?(fs|os|inspector|perf_hooks|module|source-map-support)$/ }, ({ importer }) =>
      /[\\/]typescript[\\/]lib[\\/]/.test(importer) ? { path: "none", namespace: "nex" } : undefined,
    );
    onLoad({ filter: /^none$/, namespace: "nex" }, () => ({ contents: "export {};" }));
  },
};

/**
 * The build of basedpyright for browsers. It takes files, but not what is in them: it does so here.
 * It is one finished file without crypto-browserify, which the package asks for nevertheless:
 * package.json puts another package in its place, because elliptic in it has a flaw without a fix.
 */
const pyright = {
  name: "pyright",
  setup({ onLoad, onResolve }) {
    onResolve({ filter: /^nex:pyright$/ }, () => ({ path: "pyright.js", namespace: "nex" }));
    onLoad({ filter: /^pyright\.js$/, namespace: "nex" }, () => {
      let code = readFileSync(join(MODULES, "browser-basedpyright/dist/pyright.worker.js"), "utf8");
      for (const [from, to] of [
        ['.getPath();this.serverOptions.serviceProvider.fs().apply({[n]:""})', '.getPath();this.serverOptions.serviceProvider.fs().apply({[n]:e.text??""})'],
        ['.getPath();this.realFs.apply({[n]:""})', '.getPath();this.realFs.apply({[n]:(0,d.deserialize)(e.data).text??""})'],
      ]) {
        if (code.split(from).length !== 2) throw new Error("basedpyright has changed: look at the changes made to it in build.mjs");
        code = code.replace(from, () => to);
      }
      return { contents: code.replace(/\n\/\/# sourceMappingURL=.*\s*$/, "\n"), loader: "file" };
    });
  },
};

/** Docker's server without Node.js. */
const docker = {
  name: "docker",
  setup({ onLoad, onResolve }) {
    onLoad({ filter: /[\\/]dockerfile-ast[\\/]lib[\\/]util\.js$/ }, ({ path }) => ({
      contents: readFileSync(path, "utf8").replace('Buffer.from(char, "UTF-8")', "new TextEncoder().encode(char)"),
    }));
    onResolve({ filter: /^\.\/dockerRegistryClient$/ }, () => ({ path: join(src, "docker-registry.mjs") }));
  },
};

// The ES modules of the packages: their other builds hide what they
// require from the bundler.
export const RESOLVE = {
  bundle: true,
  // aliases are looked up from here, not from where the script is started
  absWorkingDir: fileURLToPath(new URL(".", import.meta.url)),
  mainFields: ["module", "main"],
  alias: { path: "path-browserify", "node:path": "path-browserify" },
  // yaml-language-server reads it when it starts, and a browser has no `process`
  // (the TypeScript compiler looks for it to tell where it runs)
  define: { "process.env.YAML_LANGUAGE_SERVER_VERSION": "undefined", "process.browser": "true", "process.arch": '"x64"',
    "process.platform": '"linux"',
    // the packages with WebAssembly look for it beside themselves
    "import.meta.url": "self.location.href" },
  plugins: [typescript, pyright, docker],
  logLevel: "warning",
  loader: { ".wasm": "file" },
};

const node = (name) => join(src, "node", `${name}.mjs`);

/** Node.js for the servers that expect it, and nothing in place of what they cannot do here. */
const played = {
  name: "node",
  setup({ onLoad, onResolve }) {
    // It looks for the folder where the schema begins further up for ever when that is the topmost
    // one, as it is for a document in no folder.
    onLoad({ filter: /[\\/]schema-files-loader[\\/]dist[\\/]index\.js$/ }, ({ path }) => {
      const code = readFileSync(path, "utf8"), line = "const parentDir = import_node_path2.default.dirname(dir);";
      if (code.split(line).length !== 2) throw new Error("@prisma/schema-files-loader has changed: look at the change made to it in build.mjs");
      return { contents: code.replace(line, `${line}\n    if (parentDir === dir) return dir;`) };
    });
    const parts = { fs: "fs", "fs/promises": "fs-promises", os: "os", util: "util", url: "url", child_process: "nothing",
      crypto: "nothing", module: "nothing", process: "process", perf_hooks: "perf",
      execa: "nothing", "vscode-languageserver/node": "connection",
      // runs the user's prisma.config.ts, which the page's policy forbids
      "@prisma/config": "prisma-config",
      // for shfmt, a program
      editorconfig: "nothing", "fs-extra": "fs-promises" };
    onResolve({ filter: /^(node:)?(fs|fs\/promises|os|util|url|child_process|crypto|module|process|perf_hooks)$/ }, ({ path }) => ({
      path: node(parts[path.replace(/^node:/, "")]),
    }));
    onResolve({ filter: /^(vscode-languageserver\/node|@prisma\/config|editorconfig|execa|fs-extra)$/ }, ({ path }) => ({ path: node(parts[path]) }));
    // bash-language-server is written for zod 3, which zod 4 has inside: its own defaults work differently
    onResolve({ filter: /^zod$/ }, () => ({ path: fileURLToPath(import.meta.resolve("zod/v3")) }));
    onResolve({ filter: /^node:path$/ }, () => ({ path: fileURLToPath(import.meta.resolve("path-browserify")) }));
    onResolve({ filter: /^\.\/(util\/)?fs$/ }, ({ importer }) =>
      /bash-language-server/.test(importer) ? { path: node("bash-files") } : undefined,
    );
    onResolve({ filter: /^web-tree-sitter$/ }, () => ({
      path: join(src, "../node_modules/web-tree-sitter/web-tree-sitter.js"),
    }));
    // all in the one version that the entries use
    onResolve({ filter: /^vscode-languageserver(\/browser(\.js)?)?$/ }, () => ({
      path: join(src, "../node_modules/vscode-languageserver/lib/browser/main.js"),
    }));
  },
};

export async function bundle(out) {
  const options = {
    ...RESOLVE,
    outdir: out,
    minify: true,
    format: "iife",
    platform: "browser",
    target: "es2022",
    legalComments: "eof",
    // WebAssembly goes beside the scripts; src/wasm.mjs fetches it from there
    assetNames: "[name]-[hash]",
    metafile: true,
  };
  const entries = (names) => names.map((name) => join(src, `${name}.mjs`));
  const built = await Promise.all([
    build({ ...options, entryPoints: entries(SERVERS) }),
    build({
      ...options,
      entryPoints: entries(NODE_SERVERS),
      inject: [node("process")],
      define: { ...RESOLVE.define, __dirname: '"/server"', global: "globalThis" },
      plugins: [played],
    }),
    // A worker's script cannot wait; a function in it can. The messages that
    // come meanwhile are handed on afterwards.
    build({
      ...options,
      format: "esm",
      entryPoints: entries(WAITING_SERVERS),
      banner: { js: "{const early=[];self.onmessage=(e)=>early.push(e);(async()=>{" },
      footer: { js: "\nfor(const e of early)self.onmessage(e)})()}" },
    }),
  ]);
  writeFileSync(join(out, "LICENSES.txt"), licenses(built.flatMap(({ metafile }) => Object.keys(metafile.inputs))));
}

/** The licenses of the packages that `files` are from: most ask to go along with every copy. */
function licenses(files) {
  const names = new Set(["browser-basedpyright"]);
  for (const file of files) {
    const name = /.*[\\/]?node_modules[\\/]((?:@[^\\/]+[\\/])?[^\\/]+)/.exec(file);
    if (name) names.add(name[0].slice(name[0].indexOf("node_modules") + "node_modules/".length).replaceAll("\\", "/"));
  }
  return [...names].sort().map((name) => {
    const folder = join(MODULES, name);
    const { version, license } = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
    const texts = readdirSync(folder).filter((f) => /^(licen[cs]e|copying|notice|thirdpartynotice)/i.test(f) && statSync(join(folder, f)).isFile());
    return [`===== ${name} ${version} (${license ?? "see below"})`, ...texts.map((f) => readFileSync(join(folder, f), "utf8").trim())].join("\n\n");
  }).join("\n\n\n");
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (!process.argv[2]) {
    console.error("usage: node build.mjs <output folder>");
    process.exit(2);
  }
  const out = resolve(process.argv[2]);
  await bundle(out);
  for (const name of ALL) {
    const { size } = statSync(join(out, `${name}.js`));
    console.log(`language server ${name}: ${(size / 1024).toFixed(0)} KB`);
  }
}
