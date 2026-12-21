#!/usr/bin/env node
// Builds the grammars that the web app loads on demand.
//
//   node crates/nex-syntax/wasm/build-grammars.mjs <out dir>
//
// The desktop program links every built-in grammar in (feature `full` of
// nex-syntax). The web app links in only the common ones (`CORE` of
// src/grammars.rs) and fetches the others when a document needs one: each
// is a WebAssembly side module, `<out dir>/<name>.wasm`, that
// src/ondemand.js links into the running app (its memory and function
// table), so that the app's own tree-sitter parses with it.
//
// A module is the grammar's C (parser.c and scanner.c, from the crate in
// Cargo's registry) and the part of a C library that tree-sitter brings for
// wasm32 (`src/wasm-stdlib`), compiled with clang as position-independent
// code. It imports only memory, the table and malloc, calloc, realloc, free
// and abort, which the app exports (src/ondemand.rs). Its highlight and
// injection queries ride along as the custom sections `nex.highlights` and
// `nex.injections`.
//
// Needs clang and wasm-ld (lld) with the wasm32 target, as build-app.sh does.
// The list below must name the grammars of `FULL` in src/grammars.rs (a test
// there checks it).

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const syntax = path.resolve(here, "..");
const repo = path.resolve(syntax, "../..");

// [grammar name, crate, source directory in the crate, highlights query]:
// the query is a path in the crate, or `queries/...` of nex-syntax when it
// starts with "nex:".
export const GRAMMARS = [
  ["ada", "tree-sitter-ada", "src", "queries/highlights.scm"],
  ["asm", "tree-sitter-asm", "src", "queries/asm/highlights.scm"],
  ["csharp", "tree-sitter-c-sharp", "src", "queries/highlights.scm"],
  ["commonlisp", "tree-sitter-commonlisp", "src", "nex:commonlisp/highlights.scm"],
  ["d", "tree-sitter-d", "src", "nex:d/highlights.scm"],
  ["dart", "tree-sitter-dart", "src", "queries/highlights.scm"],
  ["elixir", "tree-sitter-elixir", "src", "queries/highlights.scm"],
  ["erlang", "tree-sitter-erlang", "src", "queries/highlights.scm"],
  ["fortran", "tree-sitter-fortran", "src", "queries/highlights.scm"],
  ["gdscript", "tree-sitter-gdscript", "src", "nex:gdscript/highlights.scm"],
  ["haskell", "tree-sitter-haskell", "src", "queries/highlights.scm"],
  ["matlab", "tree-sitter-matlab", "src", "nex:matlab/highlights.scm"],
  ["objc", "tree-sitter-objc", "src", "queries/highlights.scm"],
  ["ocaml", "tree-sitter-ocaml", "grammars/ocaml/src", "queries/highlights.scm"],
  ["pascal", "tree-sitter-pascal", "src", "nex:pascal/highlights.scm"],
  ["powershell", "tree-sitter-powershell", "src", "queries/highlights.scm"],
  ["r", "tree-sitter-r", "src", "queries/highlights.scm"],
  ["sas", "tree-sitter-sas", "src", "queries/highlights.scm"],
  ["scala", "tree-sitter-scala", "src", "queries/highlights.scm"],
  ["scheme", "tree-sitter-scheme", "src", "queries/highlights.scm"],
  ["sql", "tree-sitter-sequel", "src", "queries/highlights.scm"],
  ["swift", "tree-sitter-swift", "src", "queries/highlights.scm"],
  ["vhdl", "tree-sitter-vhdl", "src", "queries/Neovim/highlights.scm"],
  ["zig", "tree-sitter-zig", "src", "queries/highlights.scm"],
];

// What a module may import: everything else must be inside it.
const ALLOWED_IMPORTS = new Set([
  "env.memory",
  "env.__indirect_function_table",
  "env.__stack_pointer",
  "env.__memory_base",
  "env.__table_base",
  "env.malloc",
  "env.calloc",
  "env.realloc",
  "env.free",
  "env.abort",
]);

function run(cmd, args, opts = {}) {
  return execFileSync(cmd, args, { stdio: ["ignore", "pipe", "inherit"], ...opts }).toString();
}

/** The directory of each package of the lock file, by name. */
function packageDirs() {
  const meta = JSON.parse(
    run("cargo", ["metadata", "--format-version", "1", "--locked"], {
      cwd: repo,
      maxBuffer: 256 * 1024 * 1024,
    }),
  );
  const dirs = new Map();
  for (const p of meta.packages) dirs.set(p.name, path.dirname(p.manifest_path));
  return dirs;
}

/** `bytes` with a custom section `name` holding `data` appended. */
function withSection(bytes, name, data) {
  const uleb = (n) => {
    const out = [];
    do {
      let b = n & 0x7f;
      n >>>= 7;
      if (n) b |= 0x80;
      out.push(b);
    } while (n);
    return out;
  };
  const nameBytes = Buffer.from(name, "utf8");
  const payload = Buffer.concat([Buffer.from(uleb(nameBytes.length)), nameBytes, Buffer.from(data, "utf8")]);
  return Buffer.concat([bytes, Buffer.from([0]), Buffer.from(uleb(payload.length)), payload]);
}

function main() {
  const out = path.resolve(process.argv[2] ?? path.join(repo, "target/web-grammars"));
  fs.mkdirSync(out, { recursive: true });
  const cc = process.env.CC_wasm32_unknown_unknown || "clang";
  const ld = process.env.WASM_LD || "wasm-ld";
  const dirs = packageDirs();
  const tsDir = dirs.get("tree-sitter");
  if (!tsDir) throw new Error("tree-sitter is not in Cargo.lock");
  const stdlib = path.join(tsDir, "src/wasm-stdlib");
  const include = path.join(here, "include");
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "nex-grammars-"));
  // clang 16 and older do not know the option that skips the pass (see
  // below): build without it there rather than fail, with a warning, as the
  // larger grammars then need much more memory. build-app.sh installs a
  // newer clang where it can.
  const skipPass = ["-mllvm", "-wasm-disable-fix-irreducible-control-flow-pass"];
  const probe = path.join(tmp, "probe.c");
  fs.writeFileSync(probe, "int f(void) { return 0; }\n");
  let canSkip = true;
  try {
    execFileSync(cc, ["--target=wasm32-unknown-unknown", ...skipPass, "-c", probe, "-o", `${probe}.o`], { stdio: "ignore" });
  } catch {
    canSkip = false;
    console.warn(`build-grammars: ${cc} does not know ${skipPass[1]}; building without it (needs much more memory)`);
  }
  const cflags = [
    "--target=wasm32-unknown-unknown",
    "-fPIC",
    "-Os",
    "-fvisibility=hidden",
    "-ffunction-sections",
    "-fdata-sections",
    "-nostdlib",
    "-w",
    `-I${include}`,
  ];

  // the C library, shared by every grammar
  const libc = [];
  for (const file of ["libc.c", "stdio.c"]) {
    const obj = path.join(tmp, `stdlib-${file}.o`);
    run(cc, [...cflags, `-I${stdlib}`, "-c", path.join(stdlib, file), "-o", obj]);
    libc.push(obj);
  }

  let total = 0;
  for (const [name, crate, srcDir, query] of GRAMMARS) {
    const dir = dirs.get(crate);
    if (!dir) throw new Error(`${crate} is not in Cargo.lock`);
    const src = path.join(dir, srcDir);
    const objs = [];
    for (const file of ["parser.c", "scanner.c"]) {
      if (!fs.existsSync(path.join(src, file))) continue;
      const obj = path.join(tmp, `${name}-${file}.o`);
      // A generated parser's lexer is one loop around a switch of
      // thousands of states: reducible control flow, which LLVM's pass that
      // fixes irreducible control flow for WebAssembly leaves as it is (the
      // output is the same byte for byte) but takes memory quadratic in the
      // size of to find out, 14 GB for Fortran's. So it is skipped there.
      const skip = file === "parser.c" && canSkip ? skipPass : [];
      run(cc, [...cflags, ...skip, `-I${src}`, "-c", path.join(src, file), "-o", obj]);
      objs.push(obj);
    }
    const parser = fs.readFileSync(path.join(src, "parser.c"), "utf8");
    const symbol = parser.match(/\b(tree_sitter_\w+)\s*\(\s*void\s*\)\s*\{/)?.[1];
    if (!symbol) throw new Error(`${crate}: no tree_sitter_* function in parser.c`);
    const wasm = path.join(tmp, `${name}.wasm`);
    run(ld, [
      "--experimental-pic",
      "-shared",
      "--no-entry",
      "--gc-sections",
      "--strip-all",
      `--export=${symbol}`,
      "--unresolved-symbols=import-dynamic",
      "-o",
      wasm,
      ...objs,
      ...libc,
    ]);

    let bytes = fs.readFileSync(wasm);
    const module = new WebAssembly.Module(bytes);
    for (const i of WebAssembly.Module.imports(module)) {
      const key = `${i.module}.${i.name}`;
      if (!ALLOWED_IMPORTS.has(key)) throw new Error(`${name}.wasm imports ${key}, which the app does not give`);
    }
    const highlights = query.startsWith("nex:")
      ? fs.readFileSync(path.join(syntax, "queries", query.slice(4)), "utf8")
      : fs.readFileSync(path.join(dir, query), "utf8");
    bytes = withSection(bytes, "nex.highlights", highlights);
    fs.writeFileSync(path.join(out, `${name}.wasm`), bytes);
    total += bytes.length;
    console.log(`build-grammars: ${name}.wasm ${(bytes.length / 1024).toFixed(0)} KiB`);
  }
  fs.rmSync(tmp, { recursive: true, force: true });
  console.log(`build-grammars: ${GRAMMARS.length} grammars, ${(total / 1024 / 1024).toFixed(1)} MiB in ${out}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
