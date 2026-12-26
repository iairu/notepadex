// Svelte components, with the converter of Svelte's own language server.

import { VERSION, parse } from "svelte/compiler";
import { svelte2tsx } from "svelte2tsx";
import jsx from "svelte2tsx/svelte-jsx-v4.d.ts";
import shims from "svelte2tsx/svelte-shims-v4.d.ts";
import ts from "typescript";
import { mappingsOf, plugin, start } from "./components.mjs";
import { LIB } from "./typescript-service.mjs";

const IGNORED = /\/\*Ωignore_startΩ\*\/[^]*?\/\*Ωignore_endΩ\*\//g;

/** The mappings without what the converter marks as its own. */
function own(code, mappings) {
  const spans = [...code.matchAll(IGNORED)].map((m) => [m.index, m.index + m[0].length]);
  if (!spans.length) return mappings;
  return mappings.map((m) => {
    const keep = m.generatedOffsets.map((at) => !spans.some(([from, to]) => from <= at && at < to));
    const kept = (list) => list.filter((_, i) => keep[i]);
    return { ...m, sourceOffsets: kept(m.sourceOffsets), generatedOffsets: kept(m.generatedOffsets), lengths: kept(m.lengths) };
  });
}

start({
  ending: "svelte",
  package: "svelte",
  libraries: { "svelte/shims.d.ts": shims, "svelte/jsx.d.ts": jsx },
  files: () => [`${LIB}svelte/shims.d.ts`, `${LIB}svelte/jsx.d.ts`],
  // unused labels (`$:`), and `export let` that the caller sets
  ignored: new Set([7028, 2454, 6387]),
  plugins: () => [
    plugin("svelte", (text, path) => {
      const isTsFile = /<script\b[^>]*\slang\s*=\s*["']?(ts|typescript)\b/.test(text);
      const { code, map } = svelte2tsx(text, {
        filename: path, isTsFile, mode: "ts", version: VERSION, parse, typingsNamespace: "svelteHTML", emitOnTemplateError: true,
      });
      return {
        code,
        mappings: own(code, mappingsOf(text, code, map.mappings)),
        kind: isTsFile ? ts.ScriptKind.TS : ts.ScriptKind.JS,
      };
    }),
  ],
  problems: ({ error }) => {
    if (!error) return [];
    const start = error.position?.[0] ?? error.start?.character ?? 0;
    return [{ start, end: error.position?.[1] ?? start + 1, message: error.message.split("\n")[0], code: error.code }];
  },
});
