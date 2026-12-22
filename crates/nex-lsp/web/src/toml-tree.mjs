// TOML documents as the JSON service of Visual Studio Code sees JSON ones,
// so that JSON schemas check them; and what is being typed at a position.

import { parseTOML, ParseError } from "toml-eslint-parser";

const name = (key) => (key.type === "TOMLBare" ? key.name : key.value);

/**
 * Parses `text` into `{ ast, root, error }`: the TOML syntax tree, the same
 * document as a tree of JSON nodes (tables are objects), or the first syntax
 * error as `{ message, offset }`. JSON nodes of keys have `property`.
 */
export function parse(text) {
  let ast;
  try {
    ast = parseTOML(text, { tomlVersion: "1.1" });
  } catch (err) {
    if (!(err instanceof ParseError)) throw err;
    let offset = Math.min(err.index, text.length);
    // what is missing at the end of a line is only noticed on the next one
    if (text[offset - 1] === "\n") {
      const before = text.slice(0, offset).trimEnd();
      if (before.endsWith("=") || /same line|Unspecified/.test(err.message)) {
        offset = Math.max(before.length - 1, 0);
      }
    }
    return { error: { message: err.message, offset } };
  }
  const root = object(0, text.length);
  for (const item of ast.body[0].body) {
    if (item.type === "TOMLKeyValue") {
      assign(root, item);
      continue;
    }
    const keys = item.key.keys;
    let table = root;
    keys.forEach((key, i) => {
      const last = i === keys.length - 1;
      table = descend(table, key, last && item.kind === "array", item.range);
    });
    for (const pair of item.body) assign(table, pair);
  }
  return { ast, root };
}

function object(offset, length) {
  return { type: "object", offset, length, properties: [], children: [] };
}

function append(table, key, value) {
  const keyNode = {
    type: "string",
    value: name(key),
    offset: key.range[0],
    length: key.range[1] - key.range[0],
  };
  const property = {
    type: "property",
    offset: keyNode.offset,
    length: value.offset + value.length - keyNode.offset,
    keyNode,
    valueNode: value,
    children: [keyNode, value],
    parent: table,
  };
  keyNode.parent = property;
  value.parent = property;
  table.properties.push(property);
  table.children.push(property);
  return value;
}

/** The table `key` of `table`, made when it is not there yet. */
function descend(table, key, asArray, range) {
  const [start, end] = range;
  let value = table.properties.find((p) => p.keyNode.value === name(key))?.valueNode;
  if (!value) {
    value = asArray
      ? { type: "array", offset: start, length: end - start, items: [], children: [] }
      : object(start, end - start);
    append(table, key, value);
  }
  if (value.type !== "array") return value;
  if (asArray) {
    const item = object(start, end - start);
    item.parent = value;
    value.items.push(item);
    value.children.push(item);
  }
  return value.items.at(-1);
}

function assign(table, pair) {
  const keys = pair.key.keys;
  for (const key of keys.slice(0, -1)) table = descend(table, key, false, pair.range);
  append(table, keys.at(-1), convert(pair.value));
}

function convert(value) {
  const [offset, end] = value.range;
  const length = end - offset;
  if (value.type === "TOMLArray") {
    const node = { type: "array", offset, length };
    node.items = value.elements.map((e) => ({ ...convert(e) }));
    for (const item of node.items) adopt(item, node);
    node.children = node.items;
    return node;
  }
  if (value.type === "TOMLInlineTable") {
    const node = object(offset, length);
    for (const pair of value.body) assign(node, pair);
    return node;
  }
  switch (value.kind) {
    case "integer":
      return { type: "number", offset, length, value: value.value, isInteger: true };
    case "float":
      return { type: "number", offset, length, value: value.value, isInteger: false };
    case "boolean":
      return { type: "boolean", offset, length, value: value.value };
    case "string":
      return { type: "string", offset, length, value: value.value };
    default:
      return { type: "string", offset, length, value: value.datetime };
  }
}

function adopt(node, parent) {
  node.parent = parent;
  // `convert` made a copy: its children belong to the copy
  for (const child of node.children ?? []) child.parent = node;
}

const BARE = /[A-Za-z0-9_-]/;

/**
 * What is typed at `offset`, found without a parser because a line that is
 * being typed is rarely valid:
 *
 * - `mode`: "header" (a table's name), "key" or "value", or undefined where
 *   nothing can be completed (comments, strings);
 * - `path`: the keys that lead there; "[]" is an item of an array;
 * - `start`: where the word being typed starts;
 * - `keys`: the keys the table has already.
 */
export function contextAt(text, offset) {
  let table = [];
  // a new frame for each line's statement and each open bracket
  let frames = [];
  let keys = new Set();
  let i = 0;
  const statement = () => ({ kind: "table", key: null, from: i, keys });
  frames.push(statement());

  const pathOf = (list) => {
    const path = [...table];
    for (const f of list) {
      if (f.kind === "array") path.push("[]");
      else if (f.key) path.push(...f.key);
    }
    return path;
  };

  while (i < offset) {
    const c = text[i];
    const top = frames.at(-1);
    if (c === "#") {
      const end = text.indexOf("\n", i);
      if (end < 0 || end >= offset) return {};
      i = end;
    } else if (c === '"' || c === "'") {
      const quote = text.startsWith(c.repeat(3), i) ? c.repeat(3) : c;
      let j = i + quote.length;
      while (j < text.length && !text.startsWith(quote, j)) {
        if (quote.length === 1 && text[j] === "\n") break;
        j += c === '"' && text[j] === "\\" ? 2 : 1;
      }
      if (text.startsWith(quote, j)) j += quote.length;
      if (j > offset || (j === offset && !text.startsWith(quote, j - quote.length))) return {};
      i = j;
    } else if (c === "\n") {
      i += 1;
      if (frames.length === 1) frames = [statement()];
    } else if (c === "[" && frames.length === 1 && !top.key && !text.slice(top.from, i).trim()) {
      const close = text.indexOf("\n", i);
      const end = close < 0 ? text.length : close;
      const open = text[i + 1] === "[" ? 2 : 1;
      if (offset <= end) {
        const typed = text.slice(i + open, offset);
        if (typed.includes("]")) return {};
        const start = wordStart(text, offset, i + open);
        return { mode: "header", path: splitKey(text.slice(i + open, start)), start, keys: new Set() };
      }
      table = splitKey(text.slice(i + open, end).replace(/\].*$/, ""));
      keys = new Set();
      i = end;
    } else if (c === "[") {
      frames.push({ kind: "array" });
      i += 1;
    } else if (c === "{") {
      i += 1;
      frames.push({ kind: "table", key: null, from: i, keys: new Set() });
    } else if (c === "]" || c === "}") {
      if (frames.length > 1) frames.pop();
      i += 1;
    } else if (c === "=" && top.kind === "table" && !top.key) {
      top.key = splitKey(text.slice(top.from, i));
      top.keys.add(top.key[0]);
      i += 1;
    } else if (c === "," && top.kind === "table" && frames.length > 1) {
      i += 1;
      top.key = null;
      top.from = i;
    } else {
      i += 1;
    }
  }
  const top = frames.at(-1);
  if (top.kind === "table" && !top.key) {
    const start = wordStart(text, offset, top.from);
    const before = splitKey(text.slice(top.from, start));
    return {
      mode: "key",
      path: [...pathOf(frames), ...before],
      start,
      keys: before.length ? new Set() : top.keys,
    };
  }
  return { mode: "value", path: pathOf(frames), start: wordStart(text, offset, 0), keys: new Set() };
}

function wordStart(text, offset, least) {
  while (offset > least && BARE.test(text[offset - 1])) offset -= 1;
  return offset;
}

/** `a."b.c".d` as its three keys; what is not a key yet is left out. */
export function splitKey(text) {
  const keys = [];
  for (const m of text.matchAll(/"((?:[^"\\\n]|\\.)*)"|'([^'\n]*)'|([A-Za-z0-9_-]+)/g)) {
    keys.push(m[1] ?? m[2] ?? m[3]);
  }
  return keys;
}
