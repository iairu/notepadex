// TOML: syntax errors, JSON schemas (Cargo.toml, pyproject.toml, and any
// file that names one in a `#:schema` line, as Taplo reads it), completion,
// hover, outline, folding and formatting.
//
// The desktop program runs Taplo. Its WebAssembly build is 27 MB, so the web
// app has this small server instead: toml-eslint-parser reads the document
// and the JSON language service checks it.

import { getLanguageService } from "vscode-json-languageservice";
import { schemas, serve } from "./server.mjs";
import { plain } from "./plain.mjs";
import { contextAt, parse as parseText } from "./toml-tree.mjs";

const ERROR = 1;
const KIND = { property: 10, value: 12, table: 9 };
const SYMBOL = { object: 19, array: 18, string: 15, number: 16, boolean: 17 };

export function create(host) {
  const service = getLanguageService(schemas(host, (uri) => service.resetSchema(uri)));
  let settings = {};

  const parsed = new WeakMap();
  const parse = (document) => {
    const known = parsed.get(document);
    if (known?.version === document.version) return known;
    const made = parseText(document.getText());
    if (made.root) made.json = service.newJSONDocument(made.root, []);
    made.version = document.version;
    parsed.set(document, made);
    return made;
  };

  /** The schema that a `#:schema <url>` line at the top names. */
  const directive = (document) => {
    for (const line of document.getText().split("\n", 20)) {
      const m = /^#:schema\s+(\S+)/.exec(line);
      if (m) return m[1];
      if (line.trim() && !line.startsWith("#")) return;
    }
  };
  const schemaOf = (document) => {
    const url = directive(document);
    return url && { $ref: url.startsWith(".") ? new URL(url, document.uri).href : url };
  };

  /** The schemas of the whole document, resolved. */
  const rootSchemas = async (document) => {
    const root = { type: "object", offset: 0, length: 0, properties: [], children: [] };
    const json = service.newJSONDocument(root, []);
    const found = await service.getMatchingSchemas(document, json, schemaOf(document));
    return found.filter((m) => !m.inverted).map((m) => m.schema);
  };

  const complete = async (document, { position }) => {
    const text = document.getText();
    const offset = document.offsetAt(position);
    const at = contextAt(text, offset);
    if (!at.mode) return null;
    let schemas = (await rootSchemas(document)).flatMap(alternatives);
    for (const key of at.path) schemas = schemas.flatMap((s) => step(s, key));
    const range = { start: document.positionAt(at.start), end: position };
    const items = new Map();
    const add = (label, newText, item) => {
      if (items.has(label)) return;
      items.set(label, {
        label,
        filterText: label,
        textEdit: { range, newText },
        insertTextFormat: 2,
        ...item,
      });
    };
    if (at.mode === "value") {
      for (const s of schemas) for (const v of values(s)) add(v, escape(v), { kind: KIND.value });
      return [...items.values()];
    }
    // `[[bin]]`: the keys are those of the array's items
    schemas = schemas.flatMap((s) => [s, ...itemsOf(s)]);
    const assigned = /^[A-Za-z0-9_-]*\s*=/.test(text.slice(offset));
    for (const s of schemas) {
      for (const [key, value] of Object.entries(s.properties ?? {})) {
        if (at.keys.has(key) || typeof value !== "object") continue;
        const kinds = alternatives(value);
        if (at.mode === "header" && !kinds.some(isTable)) continue;
        const bare = /^[A-Za-z0-9_-]+$/.test(key) ? key : JSON.stringify(key);
        const typed = at.mode === "header" || assigned;
        add(key, escape(bare) + (typed ? "" : ` = ${placeholder(kinds)}`), {
          kind: at.mode === "header" ? KIND.table : KIND.property,
          documentation: describe(value),
          deprecated: Boolean(value.deprecationMessage ?? value.deprecated),
        });
      }
    }
    return [...items.values()];
  };

  const hover = async (document, { position }) => {
    const { root, json } = parse(document);
    if (!root) return null;
    const offset = document.offsetAt(position);
    const found = leafAt(root, offset);
    if (!found) return null;
    const { node, about } = found;
    const matches = await service.getMatchingSchemas(document, json, schemaOf(document));
    for (const m of matches) {
      if (m.node !== about || m.inverted) continue;
      const value = describe(m.schema);
      if (value) return { contents: { kind: "plaintext", value }, range: rangeOf(document, node) };
    }
    return null;
  };

  return {
    capabilities: {
      completionProvider: { triggerCharacters: [".", "=", "[", '"'] },
      hoverProvider: true,
      documentSymbolProvider: true,
      documentFormattingProvider: true,
      foldingRangeProvider: true,
    },
    configure({ toml = {} }) {
      settings = toml;
      service.configure({
        validate: true,
        schemas: (toml.schemas ?? []).map((s) => ({
          uri: s.url ?? `schema:${JSON.stringify(s.fileMatch)}`,
          fileMatch: s.fileMatch,
          schema: s.schema,
        })),
      });
    },
    async validate(document) {
      if (settings.validate?.enable === false) return [];
      const { error, json } = parse(document);
      if (error) {
        const start = document.positionAt(error.offset);
        const end = { line: start.line, character: start.character + 1 };
        return [{ range: { start, end }, severity: ERROR, source: "toml", message: error.message }];
      }
      const problems = await service.doValidation(
        document,
        json,
        { schemaRequest: "warning", schemaValidation: "warning", comments: "ignore" },
        schemaOf(document),
      );
      return problems.map((p) => ({ ...p, source: "toml" }));
    },
    requests: {
      "textDocument/completion": complete,
      "textDocument/hover": hover,
      "textDocument/documentSymbol": (d) => symbols(d, parse(d).ast),
      "textDocument/foldingRange": (d) => folds(d, parse(d).ast),
      "textDocument/formatting": (d) => format(d, parse(d).ast),
    },
  };
}

// ----- schemas ---------------------------------------------------------------

/** A schema with everything it combines (`allOf`, `anyOf`...). */
function alternatives(schema, depth = 0) {
  if (!schema || typeof schema !== "object" || depth > 8) return [];
  const inner = [schema.allOf, schema.anyOf, schema.oneOf, schema.then, schema.else].flat();
  return [schema, ...inner.flatMap((s) => alternatives(s, depth + 1))];
}

const types = (schema) => [schema.type ?? []].flat();
const itemsOf = (schema) => [schema.items ?? []].flat().flatMap((s) => alternatives(s));
const isTable = (schema) =>
  types(schema).includes("object") ||
  Boolean(schema.properties) ||
  itemsOf(schema).some((s) => types(s).includes("object") || s.properties);

/** The schemas of `key` in a table (or an array of tables) of `schema`. */
function step(schema, key) {
  if (key === "[]") return itemsOf(schema);
  return [schema, ...itemsOf(schema)].flatMap((s) => {
    const known = s.properties?.[key];
    if (known) return alternatives(known);
    const patterns = Object.entries(s.patternProperties ?? {}).filter(([p]) => {
      try {
        return new RegExp(p, "u").test(key);
      } catch {
        return false;
      }
    });
    if (patterns.length) return patterns.flatMap(([, v]) => alternatives(v));
    return alternatives(s.additionalProperties);
  });
}

/** The values a schema names, written as TOML. */
function values(schema) {
  const listed = [...(schema.enum ?? [])];
  if (schema.const !== undefined) listed.push(schema.const);
  if (types(schema).includes("boolean")) listed.push(true, false);
  if (schema.default !== undefined) listed.push(schema.default);
  listed.push(...(Array.isArray(schema.examples) ? schema.examples : []));
  return listed
    .filter((v) => ["string", "number", "boolean"].includes(typeof v))
    .map((v) => JSON.stringify(v));
}

/** What to put after `key = `, as a snippet. */
function placeholder(schemas) {
  const all = schemas.flatMap(types);
  if (all.includes("string") || schemas.some((s) => typeof s.enum?.[0] === "string")) return '"$1"';
  if (all.includes("array")) return "[$1]";
  if (all.includes("object")) return "{ $1 }";
  return "$1";
}

const escape = (text) => text.replace(/[\\$}]/g, "\\$&");

function describe(schema) {
  for (const s of alternatives(schema)) {
    const text = [s.title, s.markdownDescription ?? s.description].filter(Boolean);
    if (text.length) return plain(text.join("\n\n"));
  }
}

// ----- the document ------------------------------------------------------------

const rangeOf = (document, { offset, length }) => ({
  start: document.positionAt(offset),
  end: document.positionAt(offset + length),
});
const range = (document, [start, end]) => ({
  start: document.positionAt(start),
  end: document.positionAt(end),
});

/**
 * The key or plain value at `offset` and the value it is about. The tables
 * are searched whole: one may lie in pieces all over the document.
 */
function leafAt(node, offset) {
  const inside = (n) => n.offset <= offset && offset <= n.offset + n.length;
  if (node.type === "object") {
    for (const { keyNode, valueNode } of node.properties) {
      if (inside(keyNode)) return { node: keyNode, about: valueNode };
      const found = leafAt(valueNode, offset);
      if (found) return found;
    }
    return;
  }
  if (node.type === "array") {
    for (const item of node.items) {
      const found = leafAt(item, offset);
      if (found) return found;
    }
    return;
  }
  return inside(node) ? { node, about: node } : undefined;
}

const keyText = (document, key) => document.getText(range(document, key.range));

function symbols(document, ast) {
  if (!ast) return [];
  const pair = (p) => ({
    name: keyText(document, p.key),
    kind: SYMBOL[
      p.value.type === "TOMLArray" ? "array"
      : p.value.type === "TOMLInlineTable" ? "object"
      : p.value.kind === "boolean" ? "boolean"
      : p.value.kind === "integer" || p.value.kind === "float" ? "number"
      : "string"
    ],
    range: range(document, p.range),
    selectionRange: range(document, p.key.range),
    children: p.value.type === "TOMLInlineTable" ? p.value.body.map(pair) : [],
  });
  return ast.body[0].body.map((item) =>
    item.type === "TOMLKeyValue"
      ? pair(item)
      : {
          name: keyText(document, item.key),
          kind: item.kind === "array" ? SYMBOL.array : SYMBOL.object,
          range: range(document, item.range),
          selectionRange: range(document, item.key.range),
          children: item.body.map(pair),
        },
  );
}

function folds(document, ast) {
  if (!ast) return [];
  const out = [];
  const add = ([start, end], kind) => {
    const startLine = document.positionAt(start).line;
    const endLine = document.positionAt(end).line;
    if (endLine > startLine) out.push({ startLine, endLine, ...(kind && { kind }) });
  };
  const value = (v) => {
    if (v.type === "TOMLArray") {
      add(v.range);
      v.elements.forEach(value);
    } else if (v.type === "TOMLInlineTable") {
      add(v.range);
      v.body.forEach((p) => value(p.value));
    } else if (v.multiline) {
      add(v.range);
    }
  };
  for (const item of ast.body[0].body) {
    if (item.type === "TOMLKeyValue") {
      value(item.value);
    } else {
      add(item.range);
      item.body.forEach((p) => value(p.value));
    }
  }
  // comments on lines that follow each other
  let run;
  const lineOf = (offset) => document.positionAt(offset).line;
  const flush = () => run && add(run, "comment");
  for (const c of ast.comments) {
    const line = lineOf(c.range[0]);
    const own = !document.getText().slice(document.offsetAt({ line, character: 0 }), c.range[0]).trim();
    if (own && run && lineOf(run[1]) === line - 1) {
      run[1] = c.range[1];
      continue;
    }
    flush();
    run = own ? [...c.range] : undefined;
  }
  flush();
  return out;
}

/**
 * Taplo's defaults for what surrounds the values: no indentation of tables
 * and keys, one space on each side of `=`, no spaces at the end of a line,
 * at most two empty lines together. Values keep their layout.
 */
function format(document, ast) {
  if (!ast) return [];
  const text = document.getText();
  const edits = [];
  const replace = (start, end, newText) => {
    if (text.slice(start, end) !== newText) edits.push({ range: range(document, [start, end]), newText });
  };
  const lineStart = (offset) => text.lastIndexOf("\n", offset - 1) + 1;
  const unindent = (offset) => {
    const start = lineStart(offset);
    if (!text.slice(start, offset).trim()) replace(start, offset, "");
  };
  // where the spaces belong to a value
  const strings = [];
  const inValues = [];
  const pair = (p, own) => {
    if (own) unindent(p.range[0]);
    replace(p.key.range[1], p.value.range[0], " = ");
    inValues.push(p.value.range);
    value(p.value);
  };
  const value = (v) => {
    if (v.type === "TOMLArray") v.elements.forEach(value);
    else if (v.type === "TOMLInlineTable") v.body.forEach((p) => pair(p, false));
    else if (v.kind === "string") strings.push(v.range);
  };
  for (const item of ast.body[0].body) {
    if (item.type === "TOMLKeyValue") {
      pair(item, true);
      continue;
    }
    const open = item.kind === "array" ? 2 : 1;
    unindent(item.range[0]);
    replace(item.range[0] + open, item.key.range[0], "");
    replace(item.key.range[1], text.indexOf("]", item.key.range[1]), "");
    item.body.forEach((p) => pair(p, true));
  }
  const within = (list, offset) => list.some(([a, b]) => a < offset && offset < b);
  for (const c of ast.comments) if (!within(inValues, c.range[0])) unindent(c.range[0]);
  // spaces at the end of a line, and more than two empty lines
  for (const m of text.matchAll(/[ \t]+(?=\r?\n|$)/g)) {
    if (!within(strings, m.index)) replace(m.index, m.index + m[0].length, "");
  }
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  for (const m of text.matchAll(/(?:\r?\n){4,}/g)) {
    if (!within(strings, m.index + 1)) replace(m.index, m.index + m[0].length, eol.repeat(3));
  }
  if (text.trim() && !text.endsWith("\n")) replace(text.length, text.length, eol);
  return edits;
}

if (globalThis.WorkerGlobalScope) serve(create);
