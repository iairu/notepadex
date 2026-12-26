// PHP, Ruby, Lua and Go: mistakes in how a document is written, from
// parsers of these languages, beside NotepadEX's built-in engine, which
// reads names and not whole programs; and Go's formatter. Each parser is
// loaded when a document of its language is opened.

import { serve, wholeRange } from "./server.mjs";
import { bytes } from "./wasm.mjs";

const ERROR = 1;
/** Mistakes said of one document: after the first ones, most follow from them. */
const MOST = 20;

const once = (load) => {
  let loading;
  return () => (loading ??= load());
};

const php = once(async () => {
  const { default: Engine } = await import("php-parser");
  return (text) => {
    const engine = new Engine({ parser: { suppressErrors: true, version: 805, extractDoc: false }, ast: { withPositions: true } });
    // (it marks the token after the mistake by its line)
    // the first alone, as PHP does: the others follow from it
    return (engine.parseCode(text).errors ?? []).slice(0, 1).map((e) => ({
      line: (e.lineNumber ?? e.loc?.start.line ?? 1) - 1,
      column: e.columnNumber ?? e.loc?.start.column,
      message: e.message.replace(/^Parse Error\s*:\s*/, "").replace(/ on line \d+$/, ""),
    }));
  };
});

const ruby = once(async () => {
  const [{ parsePrism }, { default: wasm }] = await Promise.all([
    import("@ruby/prism/src/parsePrism.js"), import("@ruby/prism/src/prism.wasm"),
  ]);
  // the parser is given its text and asks the system for nothing that matters
  const BAD_FILE = 8;
  const refused = () => BAD_FILE;
  const system = {
    fd_close: refused, fd_prestat_get: refused, fd_prestat_dir_name: refused, fd_seek: refused, fd_write: refused,
    proc_exit(code) {
      throw new Error(`the parser of Ruby stopped (${code})`);
    },
    random_get: () => 0,
  };
  const { instance } = await WebAssembly.instantiate(await bytes(wasm), { wasi_snapshot_preview1: system });
  instance.exports._initialize?.();
  return (text) => {
    const source = new TextEncoder().encode(text);
    const decoder = new TextDecoder();
    const offset = (at) => decoder.decode(source.subarray(0, at)).length;
    return parsePrism(instance.exports, source, {}).errors.slice(0, MOST).map(({ location: l, message }) => ({
      start: offset(l.startOffset), end: offset(l.startOffset + l.length), message,
    }));
  };
});

const lua = once(async () => {
  const { default: luaparse } = await import("luaparse");
  const versions = ["5.3", "LuaJIT", "5.2", "5.1"];
  return (text) => {
    // what Lua 5.4 added, which the parser does not know
    const known = text.replace(/<\s*(const|close)\s*>/g, (m) => " ".repeat(m.length)).replace(/^#.*/, (m) => " ".repeat(m.length));
    let first;
    for (const luaVersion of versions) {
      try {
        luaparse.parse(known, { luaVersion, comments: false, scope: false, encodingMode: "none" });
        return [];
      } catch (e) {
        if (e.index === undefined) throw e;
        first ??= { start: Math.min(e.index, Math.max(text.length - 1, 0)), message: e.message.replace(/^\[\d+:\d+\]\s*/, "") };
      }
    }
    return [first];
  };
});

const go = once(async () => {
  const [{ createFormatter }, { default: wasm }] = await Promise.all([
    import("@wasm-fmt/gofmt/factory"), import("@wasm-fmt/gofmt/wasm"),
  ]);
  return createFormatter(await WebAssembly.compile(await bytes(wasm)));
});
const goErrors = async () => {
  const { format } = await go();
  return (text) => {
    try {
      format(text);
      return [];
    } catch (e) {
      const all = [...String(e.message ?? e).matchAll(/(\d+):(\d+): ([^\n]+)/g)];
      return all.map(([, line, column, message]) => ({ line: line - 1, bytes: column - 1, message }));
    }
  };
};

const PARSERS = { php, ruby, lua, go: goErrors };

export function create() {
  const place = (document, e) => {
    if (e.start !== undefined) {
      return { start: document.positionAt(e.start), end: document.positionAt(Math.max(e.end ?? 0, e.start + 1)) };
    }
    const line = Math.min(e.line, document.lineCount - 1);
    const text = document.getText({ start: { line, character: 0 }, end: { line: line + 1, character: 0 } }).trimEnd();
    if (e.bytes !== undefined || e.column !== undefined) {
      const character = e.column ?? new TextDecoder().decode(new TextEncoder().encode(text).subarray(0, e.bytes)).length;
      const word = /^[\p{L}\p{N}_$]+/u.exec(text.slice(character))?.[0].length ?? 1;
      return { start: { line, character }, end: { line, character: character + word } };
    }
    return { start: { line, character: text.length - text.trimStart().length }, end: { line, character: text.length } };
  };
  return {
    capabilities: { documentFormattingProvider: true },
    async validate(document) {
      const parser = PARSERS[document.languageId];
      const text = document.getText();
      if (!parser || !text.trim()) return [];
      return (await parser())(text).slice(0, MOST).map((e) => ({
        range: place(document, e), severity: ERROR, source: document.languageId, message: e.message,
      }));
    },
    requests: {
      "textDocument/formatting": async (document) => {
        if (document.languageId !== "go") return null;
        const old = document.getText();
        const newText = (await go()).format(old);
        return newText === old ? [] : [{ range: wholeRange(document), newText }];
      },
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
