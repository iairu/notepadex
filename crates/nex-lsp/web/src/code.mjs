// The languages whose own servers are programs that no browser can run: C
// and C++, C#, Java, Go, Rust and many more. This reads the documents of the
// opened folder: what is defined where, by its name. It knows no types: two
// things with one name are both offered.

import { GRAMMARS } from "./code-grammars.mjs";
import { KIND } from "./code-kinds.mjs";
import { reader as treeReader } from "./code-tree.mjs";
import { reader as wordReader, WORDS } from "./code-words.mjs";
import { ending, Project } from "./project.mjs";
import { serve } from "./server.mjs";

/** The files of each group of languages, and the language they are read as. */
const FILES = {
  c: { c: "c", h: "cpp", cpp: "cpp", cc: "cpp", cxx: "cpp", hh: "cpp", hpp: "cpp", hxx: "cpp", ino: "cpp", inl: "cpp", ipp: "cpp" },
  objc: { m: "objective-cpp", mm: "objective-cpp", h: "objective-cpp" },
  csharp: { cs: "csharp" }, java: { java: "java" }, go: { go: "go" }, rust: { rs: "rust" },
  kotlin: { kt: "kotlin", kts: "kotlin" }, scala: { scala: "scala", sc: "scala", sbt: "scala" }, swift: { swift: "swift" },
  php: { php: "php", phtml: "php", inc: "php" }, ruby: { rb: "ruby", rake: "ruby" }, lua: { lua: "lua" }, dart: { dart: "dart" },
  elixir: { ex: "elixir", exs: "elixir" }, solidity: { sol: "solidity" }, r: { r: "r" }, terraform: { tf: "terraform", tofu: "terraform" },
  zig: { zig: "zig" }, bicep: { bicep: "bicep" }, groovy: { groovy: "groovy", gradle: "groovy" }, haskell: { hs: "haskell" },
  odin: { odin: "odin" }, powershell: { ps1: "powershell", psm1: "powershell" }, starlark: { bzl: "starlark", bazel: "starlark", star: "starlark" },
  sql: { sql: "sql" }, perl: { pl: "perl", pm: "perl", t: "perl" }, raku: { raku: "raku", rakumod: "raku" }, erlang: { erl: "erlang", hrl: "erlang" },
  ocaml: { ml: "ocaml", mli: "ocaml" }, fsharp: { fs: "fsharp", fsi: "fsharp", fsx: "fsharp" }, nim: { nim: "nim" },
  tex: { tex: "latex", sty: "latex", cls: "latex" }, gdscript: { gd: "gdscript" },
  fortran: { f: "fortran", for: "fortran", f77: "fortran", f90: "fortran", f95: "fortran", f03: "fortran", f08: "fortran" }, d: { d: "d", di: "d" },
  cmake: { cmake: "cmake", txt: undefined }, makefile: { mk: "makefile", mak: "makefile" }, asm: { asm: "asm", s: "asm", inc: "asm" },
  vhdl: { vhd: "vhdl", vhdl: "vhdl" }, verilog: { v: "verilog", sv: "verilog", vh: "verilog", svh: "verilog" }, ada: { adb: "ada", ads: "ada" },
  pascal: { pas: "pascal", pp: "pascal", dpr: "pascal", lpr: "pascal", inc: "pascal" }, matlab: { m: "matlab" }, coffeescript: { coffee: "coffeescript" },
  forth: { fth: "forth", forth: "forth" }, scheme: { scm: "scheme", ss: "scheme", rkt: "scheme" }, lisp: { lisp: "commonlisp", lsp: "commonlisp", cl: "commonlisp" },
  clojure: { clj: "clojure", cljs: "clojure", cljc: "clojure" }, cobol: { cbl: "cobol", cob: "cobol", cpy: "cobol" }, typst: { typ: "typst" },
  gleam: { gleam: "gleam" }, nix: { nix: "nix" }, fish: { fish: "fish" }, proto: { proto: "proto" }, rst: { rst: "restructuredtext" }, julia: { jl: "julia" },
  glsl: { glsl: "glsl", vert: "glsl", frag: "glsl", geom: "glsl", comp: "glsl", tesc: "glsl", tese: "glsl" }, wgsl: { wgsl: "wgsl" },
};

/** A document longer than this is not read: it would keep everything else waiting. */
const LONGEST = 2_000_000;
/** Other files: how long, and how many, are read for their names. */
const LONGEST_OTHER = 500_000;
const MOST_OTHERS = 4000;
const MOST_ITEMS = 300;
/** Milliseconds that a completion waits for the names of all files. */
const PATIENCE = 400;

const FUNCTIONS = new Set([KIND.function, KIND.method, KIND.constructor]);
const COMPLETION = {
  [KIND.module]: 9, [KIND.class]: 7, [KIND.method]: 2, [KIND.property]: 10, [KIND.field]: 5, [KIND.constructor]: 4, [KIND.enum]: 13,
  [KIND.interface]: 8, [KIND.function]: 3, [KIND.variable]: 6, [KIND.constant]: 21, [KIND.enumMember]: 20, [KIND.struct]: 22, [KIND.type]: 25, [KIND.parameter]: 6,
};
const KEYWORD = 14;
const ONLY_LOCAL = "Only names inside of one function can be renamed here: without the language's own server, NotepadEX does not know which others are meant.";

export function create(host) {
  const active = new Set();
  const groupOf = (language) => (GRAMMARS[language] ?? WORDS[language])?.group;
  const languageOf = (uri) => {
    for (const group of active) {
      const language = FILES[group]?.[ending(uri)];
      if (language) return language;
    }
    return undefined;
  };
  const project = new Project(host, (uri) => !!languageOf(uri), () => indexes.clear());
  /** Group of languages -> what the files of the folder define, as they were read. */
  const indexes = new Map();

  const readers = new Map();
  const reader = (language) => {
    let made = readers.get(language);
    if (!made) {
      made = GRAMMARS[language] ? treeReader(language) : Promise.resolve(wordReader(language));
      readers.set(language, made);
      made.catch(() => readers.delete(language));
    }
    return made;
  };
  /** The start of a name, up to where the cursor is. */
  const unfinished = async (language) => {
    const { word = "[\\p{L}_][\\p{L}\\p{N}_]*" } = await reader(language);
    return new RegExp(`[$@%&]*(?:${word})?$`, "u");
  };
  /** Names are the same with and without the signs that some languages put before them. */
  const bare = (name) => name.replace(/^[$@%&]+[.!]?(?=.)/, "");
  /** What tells names of a language apart. */
  const keyOf = (language) => ((GRAMMARS[language] ?? WORDS[language])?.ignoreCase ? (name) => bare(name).toLowerCase() : bare);

  // ----- what is in a document

  const known = new WeakMap();
  /** `{ defs, ids, quiet }` of a document; `whole`: with the names it uses. */
  async function facts(document, language, whole, keep = true) {
    const old = known.get(document);
    if (old?.version === document.version && (old.whole || !whole)) return old;
    const text = document.getText();
    const read = text.length <= LONGEST ? (await reader(language)).read(text, whole) : { defs: [], ids: [], quiet: [] };
    const open = [];
    for (const d of read.defs) {
      while (open.length && open.at(-1).end < d.end) open.pop();
      d.parent = open.at(-1);
      d.inside = d.parent && (FUNCTIONS.has(d.parent.kind) ? d.parent : d.parent.inside);
      if (d.inside && !d.inside.name) d.inside = undefined;
      if (d.kind === KIND.parameter && !d.parent) d.kind = KIND.variable;
      if (d.kind === KIND.function && d.parent && [KIND.class, KIND.struct, KIND.interface, KIND.enum].includes(d.parent.kind)) d.kind = KIND.method;
      open.push(d);
    }
    const key = keyOf(language);
    for (const d of read.defs) d.key = key(d.name);
    const made = { version: document.version, whole, uri: document.uri, document, language, key, ...read };
    if (keep) known.set(document, made);
    return made;
  }
  const opened = async (document) => {
    const group = groupOf(document.languageId);
    if (!group) return undefined;
    if (!active.has(group)) {
      active.add(group);
      // the files of this language are read as well from now on
      if (project.loading) project.loading = project.loading.catch(() => {}).then(() => project.refresh());
    }
    return facts(document, document.languageId, true);
  };

  /** The open documents of a group of languages, and the files that are not open. */
  const openIn = (group) => [...host.documents.values()].filter((d) => groupOf(d.languageId) === group);
  function* filesIn(group) {
    let left = MOST_OTHERS;
    for (const [uri, { document }] of project.files) {
      const language = FILES[group]?.[ending(uri)];
      if (!language || !document || document.getText().length > LONGEST_OTHER) continue;
      yield [document, language];
      if (!--left) return;
    }
  }
  const breath = () => {
    let until = Date.now() + 30;
    return async () => {
      if (Date.now() < until) return;
      // let what is asked meanwhile come first
      await new Promise((r) => setTimeout(r, 0));
      until = Date.now() + 30;
    };
  };
  const collect = (all, read) => {
    for (const d of read.defs) {
      if (d.inside || d.kind === KIND.parameter) continue;
      const list = all.get(d.key);
      if (list) list.push({ d, read });
      else all.set(d.key, [{ d, read }]);
    }
  };
  /**
   * What is defined in a group of languages, without what is in functions.
   * With `patience`, in milliseconds, it may be of the files read so far:
   * then it is not `complete`.
   */
  async function names(group, patience) {
    await project.ready();
    if (!indexes.has(group)) {
      const all = new Map();
      const index = { all, complete: false };
      indexes.set(group, index);
      index.done = (async () => {
        const rest = breath();
        for (const [document, language] of filesIn(group)) {
          collect(all, await facts(document, language, false));
          await rest();
        }
        index.complete = true;
      })();
    }
    const index = indexes.get(group);
    await (patience ? Promise.race([index.done, new Promise((r) => setTimeout(r, patience))]) : index.done);
    const { all: files, complete } = index;
    // open documents as they are in the editor, in place of their files
    const open = new Map();
    for (const d of openIn(group)) collect(open, await facts(d, d.languageId, true));
    const closed = (list) => list?.filter(({ read }) => !host.documents.has(read.uri)) ?? [];
    return {
      complete,
      get: (name) => [...(open.get(name) ?? []), ...closed(files.get(name))],
      * [Symbol.iterator]() {
        for (const list of open.values()) yield* list;
        for (const list of files.values()) yield* closed(list);
      },
    };
  }

  // ----- what is meant at a position

  const idAt = (read, offset) => {
    const at = (list) => list.find((i) => i.at <= offset && offset <= i.to);
    return at(read.ids) ?? at(read.defs);
  };
  const isQuiet = (read, offset) => read.quiet.some(([a, b]) => a < offset && offset < b);
  /** Whether a name is a member of what stands before it. */
  const isMember = (text, at) => /(?:\.|->|::|\?\.)\s*$/.test(text.slice(Math.max(0, at - 8), at)) && !/\.\.\s*$/.test(text.slice(Math.max(0, at - 8), at));
  /** The definition inside of the function around `at`, closest first. */
  const local = (read, name, at) => {
    let best;
    for (const d of read.defs) {
      if (d.key !== name || !(d.inside ?? (d.kind === KIND.parameter && d.parent))) continue;
      const scope = d.inside ?? d.parent;
      if (at < scope.start || at > scope.end) continue;
      if (!best || scope.start > (best.inside ?? best.parent).start || (d.at <= at && best.at > at)) best = d;
    }
    return best;
  };
  async function definitions(document, read, id) {
    const name = read.key(id.name);
    if (!isMember(document.getText(), id.at)) {
      const near = local(read, name, id.at);
      if (near) return [{ d: near, read }];
    }
    return (await names(groupOf(document.languageId))).get(name);
  }
  const location = (read, { at, to }) => ({ uri: read.uri, range: range(read.document, at, to) });
  const range = (document, start, end) => ({ start: document.positionAt(start), end: document.positionAt(end) });

  /** Every use of the name at a position. */
  async function uses(document, position, everywhere) {
    const read = await opened(document);
    const id = read && idAt(read, document.offsetAt(position));
    if (!id) return [];
    const name = read.key(id.name);
    const text = document.getText();
    const near = isMember(text, id.at) ? undefined : local(read, name, id.at);
    const places = (r) => {
      const content = r.document.getText();
      const list = [...r.ids, ...r.defs.filter((d) => !r.ids.some((i) => i.at === d.at))].filter((i) => r.key(i.name) === name);
      const starts = new Set(r.defs.filter((d) => d.key === name).map((d) => d.at));
      return list
        .filter((i) => {
          const own = isMember(content, i.at) ? undefined : local(r, name, i.at);
          return r === read ? own === near : !own;
        })
        .map((i) => ({ read: r, id: i, defines: starts.has(i.at) }));
    };
    if (near || !everywhere) return places(read);
    await project.ready();
    const all = places(read);
    const group = groupOf(document.languageId);
    const rest = breath();
    for (const d of openIn(group)) if (d !== document) all.push(...places(await facts(d, d.languageId, true)));
    for (const [d, language] of filesIn(group)) {
      if (host.documents.has(d.uri) || !(keyOf(language) === bare ? d.getText() : d.getText().toLowerCase()).includes(name)) continue;
      all.push(...places(await facts(d, language, true, false)));
      await rest();
    }
    return all;
  }

  // ----- how it is shown

  /** The definition as it is written, up to its body, and the comment above it. */
  function describe({ d, read }) {
    const text = read.document.getText();
    let head = text.slice(d.start, Math.min(d.end, d.start + 600));
    const after = d.to - d.start;
    const body = head.slice(after).search(FUNCTIONS.has(d.kind) || d.kind === KIND.class || d.kind === KIND.struct || d.kind === KIND.interface || d.kind === KIND.enum ? /\s*(?:\{|=>|\bdo\b|\n\s*\n|:\s*\n|\n(?![^(]*\)))/ : /\s*\n/);
    if (body >= 0) head = head.slice(0, after + body);
    head = head.replace(/\s*\n\s*/g, " ").trim().replace(/;$/, "").slice(0, 300);
    const lines = text.slice(0, d.start).split("\n");
    lines.pop();
    const said = [];
    while (said.length < 30 && lines.length && /^\s*(?:\/\/|\/\*|\*|#(?!\s*(?:include|define|if|endif|pragma|else))|--|;|%|"""|=begin)/.test(lines.at(-1))) {
      said.unshift(lines.pop().replace(/^\s*(?:\/\/+[!/]?|\/\*+|\*+\/?|#+|--+|;+|%+)\s?/, "").replace(/\s*\*\/\s*$/, ""));
    }
    const doc = said.join("\n").replace(/<\/?(?:summary|para|remarks)>/g, "").trim();
    return { head, doc };
  }
  const symbolKind = (kind) => (kind === KIND.parameter ? KIND.variable : kind);

  return {
    capabilities: {
      completionProvider: { triggerCharacters: [".", ">", ":"] },
      hoverProvider: true,
      signatureHelpProvider: { triggerCharacters: ["(", ","], retriggerCharacters: [")"] },
      definitionProvider: true,
      referencesProvider: true,
      documentHighlightProvider: true,
      documentSymbolProvider: true,
      workspaceSymbolProvider: true,
      renameProvider: { prepareProvider: true },
    },
    requests: {
      "textDocument/completion": async (document, { position }) => {
        const read = await opened(document);
        const offset = document.offsetAt(position);
        if (!read || isQuiet(read, offset)) return null;
        const text = document.getText();
        const typed = (await unfinished(document.languageId)).exec(text.slice(Math.max(0, offset - 100), offset))[0];
        const from = offset - typed.length;
        const member = isMember(text, from);
        const before = text[offset - 1];
        // (the characters that ask for it by themselves: only as part of these)
        if (!typed && !member) return null;
        if (!typed && before !== "." && before !== ">" && before !== ":") return null;
        const wanted = bare(typed).toLowerCase();
        const items = new Map();
        const add = (d, from_, sort) => {
          const name = bare(d.name);
          if (items.has(name) || items.size >= MOST_ITEMS || !name.toLowerCase().startsWith(wanted) || (d.at < offset && offset <= d.to && from_ === read)) return;
          items.set(name, {
            label: d.name, filterText: d.name, kind: COMPLETION[d.kind] ?? 6, sortText: `${sort}${name}`,
            detail: describe({ d, read: from_ }).head,
            textEdit: { range: range(document, from, offset), newText: member ? name : d.name },
          });
        };
        if (!member) {
          for (const d of read.defs) {
            const scope = d.inside ?? (d.kind === KIND.parameter ? d.parent : undefined);
            if (scope && scope.start <= offset && offset <= scope.end) add(d, read, 0);
          }
        }
        const found = await names(groupOf(document.languageId), PATIENCE);
        // after a dot, what is in something; but not all languages have it so
        for (const all of member ? [false, true] : [true]) {
          if (member && items.size) break;
          for (const { d, read: r } of found) {
            if (all || d.parent || FUNCTIONS.has(d.kind) || d.kind === KIND.field) add(d, r, r === read ? 1 : 2);
          }
        }
        if (!member) {
          for (const word of (await reader(document.languageId)).keywords) {
            if (!items.has(word) && word.toLowerCase().startsWith(wanted)) items.set(word, { label: word, kind: KEYWORD, sortText: `3${word}` });
          }
        }
        return { isIncomplete: items.size >= MOST_ITEMS || !found.complete, items: [...items.values()] };
      },
      "textDocument/hover": async (document, { position }) => {
        const read = await opened(document);
        const id = read && idAt(read, document.offsetAt(position));
        if (!id) return null;
        const found = await definitions(document, read, id);
        if (!found.length) return null;
        const seen = new Set();
        const parts = [];
        for (const f of found) {
          const { head, doc } = describe(f);
          if (seen.has(head)) continue;
          seen.add(head);
          if (parts.length === 5) {
            parts.push(`… and ${found.length - 5} more with this name`);
            break;
          }
          parts.push(doc ? `${head}\n\n${doc}` : head);
        }
        return { contents: { kind: "plaintext", value: parts.join("\n\n") }, range: range(document, id.at, id.to) };
      },
      "textDocument/signatureHelp": async (document, { position }) => {
        const read = await opened(document);
        if (!read) return null;
        const offset = document.offsetAt(position);
        const text = document.getText();
        let depth = 0, commas = 0, at = offset - 1;
        for (const stop = Math.max(0, offset - 3000); at >= stop; at--) {
          if (isQuiet(read, at + 0.5)) continue;
          const c = text[at];
          if (c === ")" || c === "]" || c === "}") depth++;
          else if (c === "(" && depth === 0) break;
          else if (c === "(" || c === "[" || c === "{") {
            if (depth === 0) return null;
            depth--;
          } else if (c === "," && depth === 0) commas++;
          else if (c === ";" && depth === 0) return null;
        }
        const name = text[at] === "(" && /([\p{L}_$][\p{L}\p{N}_$]*)\s*(?:<[^<>()]*>)?\s*$/u.exec(text.slice(Math.max(0, at - 200), at))?.[1];
        if (!name) return null;
        const found = ((await names(groupOf(document.languageId))).get(read.key(name))).filter(({ d }) => FUNCTIONS.has(d.kind));
        if (!found.length || found.some(({ d, read: r }) => r === read && d.to <= at && at <= d.to + 2)) return null;
        const signatures = found.slice(0, 10).map((f) => {
          const { head, doc } = describe(f);
          const open = head.indexOf("(", head.indexOf(name));
          const parameters = [];
          let level = 0, start = open + 1;
          for (let i = open; open >= 0 && i < head.length; i++) {
            if ("([{<".includes(head[i])) level++;
            else if (")]}".includes(head[i]) || (head[i] === ">" && head[i - 1] !== "-" && head[i - 1] !== "=")) level--;
            if ((level === 1 && head[i] === ",") || level === 0) {
              if (head.slice(start, i).trim()) parameters.push({ label: [start + (head.slice(start, i).length - head.slice(start, i).trimStart().length), i] });
              start = i + 1;
              if (level === 0) break;
            }
          }
          return { label: head, documentation: doc || undefined, parameters };
        });
        const fits = signatures.findIndex((s) => s.parameters.length > commas);
        return { signatures, activeSignature: Math.max(fits, 0), activeParameter: commas };
      },
      "textDocument/definition": async (document, { position }) => {
        const read = await opened(document);
        const id = read && idAt(read, document.offsetAt(position));
        return id ? (await definitions(document, read, id)).slice(0, 100).map(({ d, read: r }) => location(r, d)) : null;
      },
      "textDocument/references": async (document, { position, context }) =>
        (await uses(document, position, true)).filter((u) => context?.includeDeclaration !== false || !u.defines).map((u) => location(u.read, u.id)),
      "textDocument/documentHighlight": async (document, { position }) =>
        (await uses(document, position, false)).map((u) => ({ range: range(document, u.id.at, u.id.to), kind: u.defines ? 3 : 2 })),
      "textDocument/documentSymbol": async (document) => {
        const read = await opened(document);
        const roots = [], made = new Map();
        for (const d of read?.defs ?? []) {
          if (d.inside || d.kind === KIND.parameter || !d.name) continue;
          const symbol = {
            name: d.name, kind: symbolKind(d.kind), children: [],
            range: range(document, Math.min(d.start, d.at), Math.max(d.end, d.to)), selectionRange: range(document, d.at, d.to),
          };
          made.set(d, symbol);
          (made.get(d.parent)?.children ?? roots).push(symbol);
        }
        return roots;
      },
      "workspace/symbol": async (_, { query }) => {
        const wanted = query.toLowerCase();
        const found = [];
        for (const group of active) {
          for (const { d, read } of await names(group)) {
            if (found.length >= 500) return found;
            if (d.name.toLowerCase().includes(wanted)) found.push({ name: d.name, kind: symbolKind(d.kind), containerName: d.parent?.name, location: location(read, d) });
          }
        }
        return found;
      },
      "textDocument/prepareRename": async (document, { position }) => {
        const read = await opened(document);
        const id = read && idAt(read, document.offsetAt(position));
        if (!id) return null;
        if (isMember(document.getText(), id.at) || !local(read, read.key(id.name), id.at)) throw new Error(ONLY_LOCAL);
        return { range: range(document, id.at, id.to), placeholder: id.name };
      },
      "textDocument/rename": async (document, { position, newName }) => {
        const read = await opened(document);
        const id = read && idAt(read, document.offsetAt(position));
        if (!id || isMember(document.getText(), id.at) || !local(read, read.key(id.name), id.at)) throw new Error(ONLY_LOCAL);
        const sign = /^[$@%&]*/.exec(id.name)[0];
        const edits = (await uses(document, position, false)).map((u) => ({
          range: range(document, u.id.at, u.id.to), newText: /^[$@%&]/.test(u.id.name) ? (/^[$@%&]/.test(newName) ? newName : sign + newName) : bare(newName),
        }));
        return { changes: { [document.uri]: edits } };
      },
    },
  };
}

if (globalThis.WorkerGlobalScope) serve(create);
