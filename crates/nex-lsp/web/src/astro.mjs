// Astro components, with Astro's own compiler, which is WebAssembly.

import { initialize } from "@astrojs/compiler";
import wasm from "@astrojs/compiler/astro.wasm";
import { mappingsOf, plugin, start } from "./components.mjs";
import ts from "typescript";
import { LIB } from "./typescript-service.mjs";
import { address } from "./wasm.mjs";


const convert = (text, options) => globalThis["@astrojs/compiler"].convertToTSX(text, options);

const TYPES = "declare const Astro: any;\ndeclare const Fragment: any;\n";
const FRONTMATTER = /^\s*---[^]*?\n---/;

start({
  ending: "astro",
  package: "astro",
  ready: initialize({ wasmURL: address(wasm) }),
  libraries: { "astro/env.d.ts": TYPES },
  files: (workspace) => {
    const folder = `${workspace.root}/node_modules/astro`;
    return workspace.packages.folder(folder) ? [`${folder}/env.d.ts`, `${folder}/astro-jsx.d.ts`] : [`${LIB}astro/env.d.ts`];
  },
  options: { jsx: ts.JsxEmit.Preserve, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext, resolveJsonModule: true, isolatedModules: true },
  plugins: () => [
    plugin("astro", (text, path) => {
      const { code, map, diagnostics } = convert(text, { filename: path, sourcemap: "external", includeScripts: false, includeStyles: false });
      const lines = text.split("\n");
      const offset = (line, column) => lines.slice(0, line - 1).reduce((n, l) => n + l.length + 1, 0) + column - 1;
      return {
        code,
        mappings: mappingsOf(text, code, JSON.parse(map).mappings),
        problems: diagnostics.filter((d) => d.severity === 1).map(({ text: message, code: number, location: l }) => {
          const start = Math.max(offset(l.line, l.column), 0);
          return { start, end: start + Math.max(l.length, 1), message, code: number };
        }),
      };
    }),
  ],
  problems: ({ problems }) => problems ?? [],
  frontmatter: FRONTMATTER,
});
