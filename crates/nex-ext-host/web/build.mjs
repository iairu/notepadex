// Builds what runs the code of extensions in the web app:
//   node build.mjs <folder>
// writes frame/index.html (the sandbox), page.js (what the app loads), host.js
// (runs extension.wasm), node.js (runs programs of npm), the modules that
// host.js needs to read a component, and licenses.txt for the packages in them.

import { build } from "esbuild";
import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { MODULES } from "./src/modules.mjs";

const here = dirname(fileURLToPath(import.meta.url));

// What Sucrase makes of `import` must work in modules that have a `require`
// or an `exports` of their own, so it calls the loader's by other names.
const sucrase = {
  name: "sucrase-names",
  setup(b) {
    b.onLoad({ filter: /sucrase[\\/]dist[\\/]esm[\\/](HelperManager|CJSImportProcessor|transformers[\\/]CJSImportTransformer)\.js$/ }, ({ path }) => {
      const contents = readFileSync(path, "utf8")
        .replaceAll("require('", "__require('")
        .replace(/\bexports(?=[.,])/g, "__exports")
        // a module's own export after the same name of an `export *`
        .replace("configurable: true, get: () => obj[key]", "$&, set: (value) => Object.defineProperty(__exports, key, {enumerable: true, configurable: true, writable: true, value})");
      if (!/__(require|exports)/.test(contents)) return { errors: [{ text: `${path} has changed` }] };
      return { contents, loader: "js" };
    });
  },
};

const jco = join(here, "node_modules/@bytecodealliance/jco-transpile");
const version = JSON.parse(readFileSync(join(jco, "package.json"), "utf8")).version;

export const options = {
  bundle: true,
  platform: "browser",
  target: "es2022",
  minify: true,
  legalComments: "none",
  logLevel: "warning",
  absWorkingDir: here,
  alias: { stream: "readable-stream" },
  define: { JCO: JSON.stringify(version), global: "globalThis", "process.env.NODE_DEBUG": "undefined" },
  external: ["node:*"],
  plugins: [sucrase],
};

/** The licenses of the packages that `files` (paths in node_modules) come from. */
function licenses(files) {
  const packages = new Set(files.map((f) => /node_modules\/(?:@[^/]+\/)?[^/]+/.exec(f)?.[0]).filter(Boolean));
  return [...packages].sort().map((dir) => {
    const at = join(here, dir);
    const { name, version, license } = JSON.parse(readFileSync(join(at, "package.json"), "utf8"));
    const texts = readdirSync(at).filter((f) => /^(licen[cs]e|copying|notice)/i.test(f));
    const text = texts.map((f) => readFileSync(join(at, f), "utf8").trim()).join("\n\n");
    return `${name} ${version} (${typeof license === "string" ? license : "see below"})\n\n${text}`;
  }).join(`\n\n${"-".repeat(78)}\n\n`) + "\n";
}

export async function buildAll(out) {
  out = resolve(out);
  mkdirSync(out, { recursive: true });
  const files = new Set();
  for (const name of ["host", "node"]) {
    const { metafile } = await build({ ...options, format: "iife", entryPoints: [`src/${name}-worker.mjs`], outfile: join(out, `${name}.js`), metafile: true });
    for (const file of Object.keys(metafile.inputs)) files.add(file);
  }
  await build({ ...options, format: "esm", entryPoints: ["src/page.mjs"], outfile: join(out, "page.js") });
  writeFileSync(join(out, "licenses.txt"), licenses([...files]));

  for (const m of MODULES) writeFileSync(join(out, m), readFileSync(join(jco, "vendor", m)));

  const script = readFileSync(join(here, "src/frame.js"), "utf8").trim();
  const hash = createHash("sha256").update(script).digest("base64");
  const policy = `default-src 'none'; script-src 'sha256-${hash}' 'unsafe-eval' 'wasm-unsafe-eval' blob:; worker-src blob:`;
  // (a folder: Vercel would redirect frame.html)
  mkdirSync(join(out, "frame"), { recursive: true });
  writeFileSync(join(out, "frame/index.html"), [
    "<!DOCTYPE html>",
    '<html lang="en">',
    '<meta charset="utf-8">',
    `<meta http-equiv="Content-Security-Policy" content="${policy}">`,
    "<title>Extensions</title>",
    `<script>${script}</script>`,
    "</html>",
    "",
  ].join("\n"));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await buildAll(process.argv[2]);
