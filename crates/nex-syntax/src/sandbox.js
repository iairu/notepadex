// Runs the grammar of an installed extension in the web app (ondemand.rs).
//
// The app's own grammars are linked into the app (ondemand.js). An
// extension is somebody else's code, so its grammar gets a memory and a
// function table of its own and cannot reach the app's: what tree-sitter
// does on the desktop with wasmtime (its wasm_store.c), done with the
// browser's WebAssembly.
//
// Tree-sitter reads the tables of a language itself and calls the language
// only to split text into tokens. So the module's data is put at the same
// address in both memories: room is set aside in the app, the module is
// started in its own memory with its data at that address, and the finished
// data is copied into the app. Every pointer in it is then right in both.
// The function pointers of the app's copy are replaced by functions made
// here, which carry the lexer's state across and call the module.

import { dylink } from "./ondemand.js";

const PAGE = 65536;
/** The size of a TSLexer, and of tree-sitter's buffer for a scanner's state. */
const LEXER_SIZE = 32;
const STATE_SIZE = 1024;
/** Where a TSLanguage (parser.h, wasm32) keeps what is used here. */
const AT = {
  abi: 0,
  externalTokens: 16,
  lexFn: 92,
  keywordLexFn: 96,
  scannerStates: 104,
  create: 112,
  destroy: 116,
  scan: 120,
  serialize: 124,
  deserialize: 128,
  end: 172,
};
/** The versions of TSLanguage that tree-sitter 0.27 reads. */
const ABI = [13, 15];

let stdlib = null;

/** The C library scanners use: tree-sitter's own build of it. */
function library() {
  stdlib ??= (async () => {
    const url = new URL("grammars/stdlib.wasm", globalThis.document?.baseURI ?? globalThis.location?.href);
    if (globalThis.NOTEPADEX_BUILD) url.searchParams.set("v", globalThis.NOTEPADEX_BUILD);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${url.pathname}: ${response.status} ${response.statusText}`);
    return WebAssembly.compile(await response.arrayBuffer());
  })().catch((err) => {
    stdlib = null;
    throw err;
  });
  return stdlib;
}

/**
 * JavaScript functions as WebAssembly ones, which a function table takes:
 * a module that imports each and exports it again. `list` holds
 * `[function, number of i32 parameters, whether it returns an i32]`.
 */
export function asWasm(list) {
  const section = (id, items) => [id, ...sized([items.length, ...items.flat()])];
  const sized = (bytes) => [...uleb(bytes.length), ...bytes];
  const uleb = (n) => (n < 128 ? [n] : [(n & 127) | 128, ...uleb(n >>> 7)]);
  const name = (i) => sized([...`f${i}`].map((c) => c.charCodeAt(0)));
  const I32 = 0x7f;
  const bytes = [
    0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...section(1, list.map(([, n, out]) => [0x60, n, ...Array(n).fill(I32), ...(out ? [1, I32] : [0])])),
    ...section(2, list.map((_, i) => [...sized([0x65]), ...name(i), 0, i])),
    ...section(7, list.map((_, i) => [...name(i), 0, i])),
  ];
  const e = Object.fromEntries(list.map(([f], i) => [`f${i}`, f]));
  const made = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(bytes)), { e });
  return list.map((_, i) => made.exports[`f${i}`]);
}

/**
 * Starts the grammar `bytes` and gives the address of its TSLanguage in the
 * app, whose `memory`, function `table` and `exports` these are.
 */
export async function loadSandboxed(name, bytes, memory, table, exports) {
  const [module, libc] = await Promise.all([WebAssembly.compile(bytes), library()]);
  const info = dylink(module);
  const base = exports.__nex_grammar_reserve(info.memorySize, Math.max(16, 2 ** info.memoryAlign)) >>> 0;
  if (!base) throw new Error("out of memory");

  // ----- its own memory: the C library and the stack at the start, the data
  // at `base`, then the lexer, the buffers and the heap
  const lexer = Math.ceil((base + info.memorySize) / 16) * 16;
  const state = lexer + LEXER_SIZE;
  const symbols = state + STATE_SIZE;
  const own = new WebAssembly.Memory({ initial: Math.ceil((symbols + PAGE) / PAGE) + 1 });
  const lib = (await WebAssembly.instantiate(libc, { env: { memory: own } })).exports;
  const tableAlign = 2 ** info.tableAlign;
  const tableBase = Math.max(1, tableAlign);
  const callbacks = tableBase + info.tableSize;
  const ownTable = new WebAssembly.Table({ element: "anyfunc", initial: callbacks + 6 });

  const i32 = (value) => new WebAssembly.Global({ value: "i32", mutable: false }, value);
  const env = {
    memory: own,
    __indirect_function_table: ownTable,
    __memory_base: i32(base),
    __table_base: i32(tableBase),
  };
  for (const i of WebAssembly.Module.imports(module)) {
    if (i.module !== "env") throw new Error(`it imports ${i.module}.${i.name}`);
    if (i.name in env) continue;
    if (i.kind === "function") {
      const given = i.name === "reset_heap" ? undefined : lib[i.name];
      env[i.name] = given ?? (() => {
        throw new Error(`it called ${i.name}`);
      });
    } else if (i.name === "__stack_pointer") {
      env[i.name] = lib.__stack_pointer;
    } else {
      throw new Error(`it imports ${i.module}.${i.name}`);
    }
  }
  const e = (await WebAssembly.instantiate(module, { env })).exports;
  e.__wasm_apply_data_relocs?.();
  const entry = Object.keys(e).find((k) => k.startsWith("tree_sitter_") && !k.includes("_external_scanner_"));
  if (!entry) throw new Error("it has no tree_sitter_* function");

  // ----- the views of both memories (a memory that grows gets a new buffer)
  let appView = new DataView(memory.buffer);
  let ownView = new DataView(own.buffer);
  const app = () => (appView.buffer === memory.buffer ? appView : (appView = new DataView(memory.buffer)));
  const mine = () => (ownView.buffer === own.buffer ? ownView : (ownView = new DataView(own.buffer)));

  let view = mine();
  const externals = () => mine().getUint32(language + AT.externalTokens, true);
  // (the heap must not be used before it is given its place)
  lib.reset_heap(symbols + PAGE / 2);
  e.__wasm_call_ctors?.();
  e._initialize?.();
  const language = e[entry]() >>> 0;
  if (language < base || language + AT.end > base + info.memorySize) throw new Error("it gave no language");
  view = mine();
  const abi = view.getUint32(language + AT.abi, true);
  if (abi < ABI[0] || abi > ABI[1]) throw new Error(`it is for version ${abi} of tree-sitter's languages`);
  if (externals() > PAGE / 2) throw new Error("it has too many external tokens");

  // ----- calls from the app into the module, and back while it reads on
  let real = null; // the app's lexer the module is reading from
  let back = null; // its functions
  let failed = false;
  const follow = () => mine().setInt32(lexer, app().getInt32(real, true), true);
  asWasm([
    [(_, skip) => (back.advance(real, skip), follow()), 2, false],
    [() => (back.markEnd(real), follow()), 1, false],
    [() => {
      const column = back.getColumn(real);
      follow();
      return column;
    }, 1, true],
    [() => back.atRangeStart(real), 1, true],
    [() => back.eof(real), 1, true],
    [() => {}, 3, false],
  ]).forEach((f, i) => {
    ownTable.set(callbacks + i, f);
    mine().setUint32(lexer + 8 + 4 * i, callbacks + i, true);
  });

  /** Calls the module; one that breaks finds no more tokens from then on. */
  const guarded = (f) => {
    if (failed) return 0;
    try {
      return f() ?? 0;
    } catch (err) {
      failed = true;
      console.error(`NotepadEX: the grammar ${name} stopped:`, err);
      return 0;
    }
  };
  const read = (from, f) =>
    guarded(() => {
      const a = app();
      real = from;
      back ??= Object.fromEntries(
        ["advance", "markEnd", "getColumn", "atRangeStart", "eof"].map((n, i) => [
          n,
          table.get(a.getUint32(from + 8 + 4 * i, true)),
        ]),
      );
      const m = mine();
      m.setInt32(lexer, a.getInt32(from, true), true);
      m.setUint16(lexer + 4, a.getUint16(from + 4, true), true);
      const found = f() ? 1 : 0;
      app().setUint16(from + 4, mine().getUint16(lexer + 4, true), true);
      return found;
    });
  const bytesOf = (m, at, n) => new Uint8Array(m.buffer, at, n);
  const fn = (field) => {
    const index = view.getUint32(language + field, true);
    return index ? ownTable.get(index) : null;
  };
  const lex = fn(AT.lexFn);
  const keyword = fn(AT.keywordLexFn);
  const outside = [[AT.lexFn, [(l, s) => read(l, () => lex(lexer, s)), 2, true]]];
  if (keyword) outside.push([AT.keywordLexFn, [(l, s) => read(l, () => keyword(lexer, s)), 2, true]]);
  if (externals()) {
    const [create, destroy, scan, serialize, deserialize] = [
      AT.create, AT.destroy, AT.scan, AT.serialize, AT.deserialize,
    ].map(fn);
    if (create) outside.push([AT.create, [() => guarded(() => create()), 0, true]]);
    if (destroy) outside.push([AT.destroy, [(p) => void guarded(() => destroy(p)), 1, false]]);
    outside.push(
      [AT.scan, [(p, l, valid) =>
        read(l, () => {
          bytesOf(own, symbols, externals()).set(bytesOf(memory, valid, externals()));
          return scan(p, lexer, symbols);
        }), 3, true]],
      [AT.serialize, [(p, to) =>
        guarded(() => {
          const n = serialize(p, state) >>> 0;
          if (n > STATE_SIZE) throw new Error("its scanner's state is too long");
          bytesOf(memory, to, n).set(bytesOf(own, state, n));
          return n;
        }), 2, true]],
      [AT.deserialize, [(p, from, n) =>
        void guarded(() => {
          if (n) bytesOf(own, state, n).set(bytesOf(memory, from, n));
          deserialize(p, n ? state : 0, n);
        }), 3, false]],
    );
  }

  // ----- the app's copy
  bytesOf(memory, base, info.memorySize).set(bytesOf(own, base, info.memorySize));
  const a = app();
  for (const field of [AT.lexFn, AT.keywordLexFn, AT.create, AT.destroy, AT.scan, AT.serialize, AT.deserialize]) {
    a.setUint32(language + field, 0, true);
  }
  const first = table.grow(outside.length);
  asWasm(outside.map(([, f]) => f)).forEach((f, i) => {
    table.set(first + i, f);
    a.setUint32(language + outside[i][0], first + i, true);
  });
  return { language, highlights: "", injections: "" };
}
