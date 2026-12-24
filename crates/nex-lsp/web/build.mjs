// Bundles the language servers of the web app into one file each.
//
//   node build.mjs <output folder>
//
// website/build-app.sh runs it after `npm ci`. The names are the scripts in
// crates/nex-lsp/src/servers.rs (WEB_WORKERS).

import { build } from "esbuild";
import { fileURLToPath } from "node:url";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

export const SERVERS = ["json", "css", "html", "toml", "yaml", "typescript"];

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

// The ES modules of the packages: their other builds hide what they
// require from the bundler.
export const RESOLVE = {
  bundle: true,
  // aliases are looked up from here, not from where the script is started
  absWorkingDir: fileURLToPath(new URL(".", import.meta.url)),
  mainFields: ["module", "main"],
  alias: { path: "path-browserify" },
  // yaml-language-server reads it when it starts, and a browser has no `process`
  // (the TypeScript compiler looks for it to tell where it runs)
  define: { "process.env.YAML_LANGUAGE_SERVER_VERSION": "undefined", "process.browser": "true" },
  plugins: [typescript],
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
