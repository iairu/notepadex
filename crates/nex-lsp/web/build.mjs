// Bundles the language servers of the web app into one file each.
//
//   node build.mjs <output folder>
//
// website/build-app.sh runs it after `npm ci`. The names are the scripts in
// crates/nex-lsp/src/servers.rs (WEB_WORKERS).

import { build } from "esbuild";
import { fileURLToPath } from "node:url";
import { statSync } from "node:fs";
import { join, resolve } from "node:path";

export const SERVERS = ["json", "css", "html", "toml", "yaml"];

// The ES modules of the packages: their other builds hide what they
// require from the bundler.
export const RESOLVE = {
  bundle: true,
  // aliases are looked up from here, not from where the script is started
  absWorkingDir: fileURLToPath(new URL(".", import.meta.url)),
  mainFields: ["module", "main"],
  alias: { path: "path-browserify" },
  // yaml-language-server reads it when it starts, and a browser has no `process`
  define: { "process.env.YAML_LANGUAGE_SERVER_VERSION": "undefined" },
  logLevel: "warning",
};

export function bundle(out) {
  const src = fileURLToPath(new URL("src/", import.meta.url));
  return build({
    ...RESOLVE,
    entryPoints: SERVERS.map((name) => join(src, `${name}.mjs`)),
    outdir: out,
    minify: true,
    format: "iife",
    platform: "browser",
    target: "es2022",
    legalComments: "eof",
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (!process.argv[2]) {
    console.error("usage: node build.mjs <output folder>");
    process.exit(2);
  }
  const out = resolve(process.argv[2]);
  await bundle(out);
  for (const name of SERVERS) {
    const { size } = statSync(join(out, `${name}.js`));
    console.log(`language server ${name}: ${(size / 1024).toFixed(0)} KB`);
  }
}
