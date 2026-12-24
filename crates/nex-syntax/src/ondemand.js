// Links a grammar's WebAssembly side module into the running web app
// (see ondemand.rs and wasm/build-grammars.mjs).
//
// The module was compiled as position-independent code: its data goes at
// `__memory_base` of the app's memory, its functions at `__table_base` of
// the app's function table, and it gets a stack of its own. What it
// imports besides is the app's allocator.

const STACK_SIZE = 256 * 1024;

/** The memory size, its alignment and the table size of the "dylink.0" section. */
export function dylink(module) {
  const section = WebAssembly.Module.customSections(module, "dylink.0")[0];
  if (!section) throw new Error("not a WebAssembly side module (no dylink.0 section)");
  const bytes = new Uint8Array(section);
  let at = 0;
  const uleb = () => {
    let value = 0;
    let shift = 0;
    let b;
    do {
      b = bytes[at++];
      value += (b & 0x7f) * 2 ** shift;
      shift += 7;
    } while (b & 0x80);
    return value;
  };
  const info = { memorySize: 0, memoryAlign: 0, tableSize: 0, tableAlign: 0 };
  while (at < bytes.length) {
    const kind = bytes[at++];
    const size = uleb();
    const end = at + size;
    if (kind === 1) {
      info.memorySize = uleb();
      info.memoryAlign = uleb();
      info.tableSize = uleb();
      info.tableAlign = uleb();
    }
    at = end;
  }
  return info;
}

function text(module, name) {
  const section = WebAssembly.Module.customSections(module, name)[0];
  return section ? new TextDecoder().decode(section) : "";
}

function grammarUrl(name) {
  const base = globalThis.document?.baseURI ?? globalThis.location?.href;
  const url = new URL(`grammars/${name}.wasm`, base);
  // the build's stamp (index.html), so a new build fetches new grammars
  if (globalThis.NOTEPADEX_BUILD) url.searchParams.set("v", globalThis.NOTEPADEX_BUILD);
  return url;
}

/**
 * Fetches `grammars/<name>.wasm`, links it into the app (its `memory`,
 * function `table` and `exports`) and gives the address of its TSLanguage
 * and its queries.
 */
export async function loadGrammar(name, memory, table, exports) {
  const url = grammarUrl(name);
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url.pathname}: ${response.status} ${response.statusText}`);
  const module = await WebAssembly.compile(await response.arrayBuffer());
  const info = dylink(module);

  const reserve = (size, align) => {
    const at = exports.__nex_grammar_reserve(size, align) >>> 0;
    if (!at) throw new Error(`${name}.wasm: out of memory`);
    return at;
  };
  const memoryBase = info.memorySize ? reserve(info.memorySize, 2 ** info.memoryAlign) : 0;
  const stack = reserve(STACK_SIZE, 16);
  // the module's functions go at the end of the table
  const tableAlign = 2 ** info.tableAlign;
  let tableBase = table.length;
  tableBase = Math.ceil(tableBase / tableAlign) * tableAlign;
  if (info.tableSize || tableBase > table.length) table.grow(tableBase - table.length + info.tableSize);

  const i32 = (value, mutable = false) => new WebAssembly.Global({ value: "i32", mutable }, value);
  const env = {
    memory,
    __indirect_function_table: table,
    __memory_base: i32(memoryBase),
    __table_base: i32(tableBase),
    __stack_pointer: i32(stack + STACK_SIZE, true),
    malloc: exports.__nex_grammar_malloc,
    calloc: exports.__nex_grammar_calloc,
    realloc: exports.__nex_grammar_realloc,
    free: exports.__nex_grammar_free,
    abort: () => {
      throw new Error(`${name}.wasm aborted`);
    },
  };
  for (const i of WebAssembly.Module.imports(module)) {
    if (i.module !== "env" || !(i.name in env)) {
      throw new Error(`${name}.wasm imports ${i.module}.${i.name}, which the app does not give`);
    }
  }
  const instance = await WebAssembly.instantiate(module, { env });
  const e = instance.exports;
  e.__wasm_apply_data_relocs?.();
  e.__wasm_call_ctors?.();
  const entry = Object.keys(e).find((k) => k.startsWith("tree_sitter_"));
  if (!entry) throw new Error(`${name}.wasm has no tree_sitter_* function`);
  return {
    language: e[entry]() >>> 0,
    highlights: text(module, "nex.highlights"),
    injections: text(module, "nex.injections"),
  };
}
