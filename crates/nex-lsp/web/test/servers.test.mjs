// The servers as the editor uses them: messages in, messages out.

import assert from "node:assert/strict";
import { test } from "node:test";
import { Worker } from "node:worker_threads";
import { serve } from "../src/server.mjs";
import * as css from "../src/css.mjs";
import * as html from "../src/html.mjs";
import * as json from "../src/json.mjs";
import * as toml from "../src/toml.mjs";
import * as typescript from "../src/typescript.mjs";
import { contextAt, parse, splitKey } from "../src/toml-tree.mjs";

/** The editor's side of web_project.rs: `files` by path, in the folder /w. */
const answers = (files) => {
  const path = (uri) => decodeURIComponent(uri.slice("file:///w/".length));
  const skipped = (name) => /(^|\/)node_modules\//.test(name);
  return {
    "nex/files": () => ({
      files: Object.keys(files).filter((f) => !skipped(f)).map((f) => ({ uri: `file:///w/${encodeURI(f)}`, stamp: null })),
    }),
    "nex/read": ({ uris }) => ({
      files: uris.map((u) => (path(u) in files ? { text: files[path(u)], stamp: files[path(u)] } : null)),
    }),
    "nex/list": ({ uris }) => ({
      folders: uris.map((u) => {
        const inside = Object.keys(files).filter((f) => f.startsWith(`${path(u)}/`));
        const names = inside.map((f) => f.slice(path(u).length + 1));
        return inside.length ? Object.fromEntries(names.map((n) => [n.split("/")[0], n.includes("/")])) : null;
      }),
    }),
  };
};

/** The text without its `|`, the first one, and where that was (-1: nowhere). */
function unmark(marked) {
  const offset = marked.indexOf("|");
  return { offset, text: offset < 0 ? marked : marked.slice(0, offset) + marked.slice(offset + 1) };
}

/**
 * A server with one document; `|` in its text is where questions are asked.
 * With `files` it is in the opened folder /w, which has them.
 */
async function open(server, uri, languageId, marked, settings, files) {
  const { offset, text } = unmark(marked);
  const before = text.slice(0, Math.max(offset, 0)).split("\n");
  const position = { line: before.length - 1, character: before.at(-1).length };
  const waiting = new Map();
  let published;
  const diagnostics = new Promise((resolve) => (published = resolve));
  const port = {
    postMessage(m) {
      if (m.method === "textDocument/publishDiagnostics") published(m.params.diagnostics);
      if (m.method?.startsWith("nex/")) {
        const result = answers(files)[m.method](m.params);
        setTimeout(() => port.onmessage({ data: { id: m.id, result } }));
      } else {
        waiting.get(m.id)?.(m);
      }
    },
  };
  serve(server.create, port);
  let id = 0;
  const notify = (method, params) => port.onmessage({ data: { method, params } });
  const request = (method, params) =>
    new Promise((resolve, reject) => {
      id += 1;
      waiting.set(id, (m) => (m.error ? reject(new Error(m.error.message)) : resolve(m.result)));
      port.onmessage({ data: { id, method, params } });
    });
  const { capabilities } = await request("initialize", files ? { rootUri: "file:///w" } : {});
  if (settings) notify("workspace/didChangeConfiguration", { settings });
  notify("textDocument/didOpen", { textDocument: { uri, languageId, version: 1, text } });
  const ask = (method, more) =>
    request(`textDocument/${method}`, { textDocument: { uri }, position, ...more });
  return { capabilities, diagnostics, notify, request, ask, text, uri };
}

/** The places in `list` as "file:line", sorted. */
const places = (list) =>
  [list ?? []].flat().map((l) => `${l.uri.replace("file:///w/", "")}:${l.range.start.line + 1}`).sort();
const labels = (list) => (list.items ?? list).map((i) => i.label);
const apply = (text, edits) => {
  const lines = text.split("\n");
  const at = (p) => lines.slice(0, p.line).reduce((n, l) => n + l.length + 1, 0) + p.character;
  return edits
    .map((e, i) => ({ a: at(e.range.start), b: at(e.range.end), i, t: e.newText }))
    .sort((x, y) => y.a - x.a || y.i - x.i)
    .reduce((s, e) => s.slice(0, e.a) + e.t + s.slice(e.b), text);
};

const SCHEMA = {
  type: "object",
  properties: {
    name: { type: "string", description: "The name." },
    mode: { enum: ["fast", "safe"] },
    tool: { type: "object", properties: { level: { type: "integer" }, on: { type: "boolean" } } },
    deps: {
      type: "object",
      additionalProperties: {
        anyOf: [
          { type: "string" },
          { type: "object", properties: { version: { type: "string" }, optional: { type: "boolean" } } },
        ],
      },
    },
    bin: { type: "array", items: { type: "object", properties: { path: { type: "string" } } } },
  },
  additionalProperties: false,
};
const schemas = (kind, file) => ({ [kind]: { schemas: [{ fileMatch: [file], schema: SCHEMA }] } });

test("every capability has a handler", () => {
  const methods = {
    completionProvider: "completion", hoverProvider: "hover",
    documentSymbolProvider: "documentSymbol", documentHighlightProvider: "documentHighlight",
    documentLinkProvider: "documentLink", definitionProvider: "definition",
    referencesProvider: "references", renameProvider: "rename", codeActionProvider: "codeAction",
    documentFormattingProvider: "formatting", documentRangeFormattingProvider: "rangeFormatting",
    foldingRangeProvider: "foldingRange", selectionRangeProvider: "selectionRange",
    signatureHelpProvider: "signatureHelp", typeDefinitionProvider: "typeDefinition",
    implementationProvider: "implementation", inlayHintProvider: "inlayHint",
  };
  const others = {
    workspaceSymbolProvider: "workspace/symbol", workspace: "workspace/willRenameFiles",
  };
  for (const server of [json, css, html, toml, typescript]) {
    const { capabilities, requests } = server.create({});
    for (const key of Object.keys(capabilities)) {
      assert.ok(requests[others[key] ?? `textDocument/${methods[key]}`], key);
    }
    assert.equal(Object.keys(requests).filter((r) => !/prepareRename|resolve$/.test(r)).length,
      Object.keys(capabilities).length);
  }
});

test("unknown requests and closed documents", async () => {
  const s = await open(json, "file:///a.json", "json", "{}");
  await assert.rejects(s.request("textDocument/moniker", {}), /not supported/);
  s.notify("textDocument/didClose", { textDocument: { uri: s.uri } });
  assert.equal(await s.ask("hover"), null);
});

test("JSON: errors, schema, completion, hover, format", async () => {
  const s = await open(json, "file:///x.json", "json", '{"mode": "slow", "n|ame": "a",}', schemas("json", "x.json"));
  const found = (await s.diagnostics).map((d) => d.message).join("\n");
  assert.match(found, /Trailing comma/);
  assert.match(found, /Value is not accepted/);
  assert.equal((await s.ask("hover")).contents.value, "The name.");
  const c = await open(json, "file:///x.json", "json", '{"|"}', schemas("json", "x.json"));
  assert.deepEqual(labels(await c.ask("completion")).sort(), ["bin", "deps", "mode", "name", "tool"]);
  const f = await open(json, "file:///y.json", "json", '{"a":1}');
  const edits = await f.ask("formatting", { options: { tabSize: 2, insertSpaces: true } });
  assert.equal(apply(f.text, edits), '{\n  "a": 1\n}');
});

test("JSON with comments and JSON5", async () => {
  const c = await open(json, "file:///tsconfig.json", "jsonc", '{ // note\n "a": 1 }');
  assert.deepEqual(await c.diagnostics, []);
  const five = await open(json, "file:///a.json5", "json5", "{a: 'b'}");
  assert.deepEqual(await five.diagnostics, []);
});

test("CSS: a misspelt property and its fix, rename, completion", async () => {
  const s = await open(css, "file:///a.css", "css", "a { colr|: red; }");
  const [problem] = await s.diagnostics;
  assert.match(problem.message, /Unknown property/);
  const actions = await s.ask("codeAction", { range: problem.range, context: { diagnostics: [] } });
  assert.match(actions[0].title, /color/);
  assert.ok(actions[0].edit);
  const v = await open(css, "file:///a.css", "css", ":root { --a|: 1px } b { width: var(--a) }");
  const edit = await v.ask("rename", { newName: "--b" });
  assert.equal(Object.values(edit.changes)[0].length, 2);
  const c = await open(css, "file:///a.css", "css", "a { display: | }");
  assert.ok(labels(await c.ask("completion")).includes("flex"));
});

test("SCSS and Less have their own syntax", async () => {
  for (const [id, text] of [["scss", "$a: 1px;\nb { c & { width: $a } }"], ["less", "@a: 1px;\nb { width: @a }"]]) {
    const s = await open(css, `file:///a.${id}`, id, text);
    assert.deepEqual((await s.diagnostics).filter((d) => d.severity === 1), []);
  }
});

test("HTML: tags, closing tags, and the CSS in <style>", async () => {
  const s = await open(html, "file:///a.html", "html", "<bo|\n");
  assert.ok(labels(await s.ask("completion")).includes("body"));
  const e = await open(html, "file:///a.html", "html", "<style>\n a { colour: red }\n b { dis| }\n</style>\n<p>é</p>");
  const problem = (await e.diagnostics).find((d) => /colour/.test(d.message));
  assert.equal(problem.range.start.line, 1);
  assert.ok(labels(await e.ask("completion")).includes("display"));
  const less = await open(html, "file:///a.html", "html", '<style lang="less">@a: 1;</style>');
  assert.deepEqual(await less.diagnostics, []);
  const r = await open(html, "file:///a.html", "html", "<di|v><b></b></div>");
  const edit = await r.ask("rename", { newName: "section" });
  assert.equal(apply(r.text, Object.values(edit.changes)[0]), "<section><b></b></section>");
});

test("links lead to the web only", async () => {
  const s = await open(css, "file:///a.css", "css", '@import "b.css";\n@import "https://example.com/c.css";');
  const targets = (await s.ask("documentLink")).map((l) => l.target).filter(Boolean);
  assert.deepEqual(targets, ["https://example.com/c.css"]);
  const h = await open(html, "file:///a.html", "html", '<a href="x.html"></a><a href="https://example.com/">');
  const found = (await h.ask("documentLink")).map((l) => l.target).filter(Boolean);
  assert.deepEqual(found, ["https://example.com/"]);
});

test("a schema that names another by a relative path", async (t) => {
  const files = {
    "https://example.com/s/main.json": { properties: { tool: { $ref: "tool.json" } } },
    "https://example.com/s/tool.json": { type: "string" },
  };
  t.mock.method(globalThis, "fetch", async (url) => new Response(JSON.stringify(files[url])));
  const settings = (file) => [{ fileMatch: [file], url: "https://example.com/s/main.json" }];
  const j = await open(json, "file:///a.json", "json", '{"tool": 5}', { json: { schemas: settings("a.json") } });
  assert.match((await j.diagnostics)[0].message, /string/);
  const o = await open(toml, "file:///a.toml", "toml", "tool = 5", { toml: { schemas: settings("a.toml") } });
  assert.match((await o.diagnostics)[0].message, /string/);
});

test("YAML: starts as a web worker, finds an error", async () => {
  // the bundle itself, in a thread that looks like a browser's worker
  const script = new URL("yaml.js", import.meta.url);
  const worker = new Worker(
    `const { parentPort } = require("node:worker_threads");
     globalThis.self = globalThis;
     globalThis.postMessage = (m) => parentPort.postMessage(m);
     const listeners = [];
     globalThis.addEventListener = (_, listener) => listeners.push(listener);
     parentPort.on("message", (data) => {
       globalThis.onmessage?.({ data });
       for (const listener of listeners) listener({ data });
     });
     const code = require("node:fs").readFileSync(new URL(${JSON.stringify(script.href)}), "utf8");
     delete globalThis.process;
     (0, eval)(code);`,
    { eval: true },
  );
  const send = (m) => worker.postMessage({ jsonrpc: "2.0", ...m });
  const textDocument = { uri: "file:///a.yaml", languageId: "yaml", version: 1, text: "a: [1, 2\nb: 3\n" };
  try {
    const found = await new Promise((resolve, reject) => {
      worker.on("error", reject);
      worker.on("message", (m) => {
        if (m.error) reject(new Error(m.error.message));
        else if (m.method === "workspace/configuration") send({ id: m.id, result: m.params.items.map(() => null) });
        else if (m.method && m.id !== undefined) send({ id: m.id, result: null });
        else if (m.method === "textDocument/publishDiagnostics") resolve(m.params.diagnostics);
        else if (m.id === 1) {
          assert.ok(m.result.capabilities.completionProvider);
          send({ method: "initialized", params: {} });
          send({ method: "textDocument/didOpen", params: { textDocument } });
        }
      });
      send({ id: 1, method: "initialize", params: { processId: null, rootUri: null, capabilities: {} } });
    });
    assert.equal(found.length, 1);
    assert.equal(found[0].severity, 1);
  } finally {
    await worker.terminate();
  }
});

test("TOML: one syntax error, where it is", async () => {
  const s = await open(toml, "file:///a.toml", "toml", "a = 1\nb = \n");
  const [d] = await s.diagnostics;
  assert.equal(d.severity, 1);
  assert.equal(d.range.start.line, 1);
  const twice = await open(toml, "file:///a.toml", "toml", "a = 1\na = 2\n");
  assert.equal((await twice.diagnostics).length, 1);
});

test("TOML: checked against a schema", async () => {
  const text = 'mode = "slow"\nother = 1\n[tool]\nlevel = "x"\n[[bin]]\npath = 1\n[deps]\na = "1"\nb = { version = 2 }\n';
  const s = await open(toml, "file:///x.toml", "toml", text, schemas("toml", "x.toml"));
  const lines = (await s.diagnostics).map((d) => d.range.start.line).sort();
  assert.deepEqual(lines, [0, 1, 3, 5, 8]);
  const good = await open(toml, "file:///x.toml", "toml", 'mode = "safe"\ntool.level = 1\n', schemas("toml", "x.toml"));
  assert.deepEqual(await good.diagnostics, []);
});

test("TOML: completion", async () => {
  const at = async (text) => {
    const s = await open(toml, "file:///x.toml", "toml", text, schemas("toml", "x.toml"));
    const items = (await s.ask("completion")) ?? [];
    return items.map((i) => i.textEdit.newText);
  };
  assert.deepEqual(await at('name = "a"\nm|\n[tool]\n'), ['mode = "$1"', "tool = { $1 }", "deps = { $1 }", "bin = [$1]"]);
  assert.deepEqual(await at("[tool]\nl|"), ["level = $1", "on = $1"]);
  assert.deepEqual(await at("[t|]"), ["tool", "deps", "bin"]);
  assert.deepEqual(await at("mode = |"), ['"fast"', '"safe"']);
  assert.deepEqual(await at("[tool]\non = |"), ["true", "false"]);
  assert.deepEqual(await at('[deps]\nserde = { version = "1", o|'), ["optional = $1"]);
  assert.deepEqual(await at("[deps.serde]\n|"), ['version = "$1"', "optional = $1"]);
  assert.deepEqual(await at("[[bin]]\n|"), ['path = "$1"']);
  assert.deepEqual(await at("tool.|"), ["level = $1", "on = $1"]);
  assert.deepEqual(await at("[tool]\nl| = 1"), ["level", "on"]);
  assert.deepEqual(await at("# m|"), []);
  assert.deepEqual(await at('name = "m|"'), []);
});

test("TOML: hover, also over a table that lies in pieces", async () => {
  const s = await open(toml, "file:///x.toml", "toml", '[tool]\non = true\n[deps]\na = "1"\n', schemas("toml", "x.toml"));
  assert.equal(await s.ask("hover", { position: { line: 1, character: 1 } }), null);
  const n = await open(toml, "file:///x.toml", "toml", 'na|me = "x"', schemas("toml", "x.toml"));
  assert.equal((await n.ask("hover")).contents.value, "The name.");
});

test("TOML: format keeps the values and strings", async () => {
  const text = '  a=1   \n\n\n\n\n\n[ b ]\n  c   =   [\n    1,  \n    2,\n  ] # end  \n  d = """\n  x  \n"""\n  # note\n  e = {f=1}';
  const s = await open(toml, "file:///x.toml", "toml", text);
  const out = apply(text, await s.ask("formatting", { options: {} }));
  assert.equal(out, 'a = 1\n\n\n[b]\nc = [\n    1,\n    2,\n  ] # end\nd = """\n  x  \n"""\n# note\ne = {f = 1}\n');
  const again = await open(toml, "file:///x.toml", "toml", out);
  assert.deepEqual(await again.ask("formatting", { options: {} }), []);
});

test("TOML: outline and folding", async () => {
  const text = "# a\n# b\n[t]\nx = 1\ny = [\n 1,\n]\n";
  const s = await open(toml, "file:///x.toml", "toml", text);
  const outline = await s.ask("documentSymbol");
  assert.deepEqual(outline.map((o) => [o.name, o.children.map((c) => c.name)]), [["t", ["x", "y"]]]);
  const folds = (await s.ask("foldingRange")).map((f) => [f.startLine, f.endLine]);
  assert.deepEqual(folds.sort(), [[0, 1], [2, 6], [4, 6]]);
});

test("TOML tree: dotted keys, arrays of tables and dates", () => {
  const { root } = parse('a.b = 1\n[[c]]\nd = 1979-05-27\n[[c]]\n[c.e]\nf = [{ g = "h" }]\n');
  const plain = (n) =>
    n.type === "object" ? Object.fromEntries(n.properties.map((p) => [p.keyNode.value, plain(p.valueNode)]))
    : n.type === "array" ? n.items.map(plain) : n.value;
  assert.deepEqual(plain(root), {
    a: { b: 1 }, c: [{ d: "1979-05-27" }, { e: { f: [{ g: "h" }] } }],
  });
  const parents = (n) => (n.children ?? []).forEach((c) => (assert.equal(c.parent, n), parents(c)));
  parents(root);
});

test("TOML context", () => {
  assert.deepEqual(splitKey('a . "b.c".\'d\''), ["a", "b.c", "d"]);
  const at = (marked) => {
    const { offset, text } = unmark(marked);
    const c = contextAt(text, offset);
    return [c.mode, c.path?.join("/")];
  };
  assert.deepEqual(at("[a.b]\nc = [\n  1, |"), ["value", "a/b/c/[]"]);
  assert.deepEqual(at("[a]\nc = [\n  { d = 1 }, { |"), ["key", "a/c/[]"]);
  assert.deepEqual(at('x = """\n[no]\n"""\ny = |'), ["value", "y"]);
  assert.deepEqual(at("[a.|"), ["header", "a"]);
});

// ----- the files of the opened folder --------------------------------------------

const SITE = {
  "css/base.css": ":root { --accent: #f00; --gap: 4px }\n.card, #menu .item { color: var(--accent) }\n",
  "css/page.css": "",
  "index.html": '<link rel="stylesheet" href="css/base.css">\n<div class="card wide">\n<p id="menu"></p></div>\n',
  "img/a.png": "",
};

test("CSS: names of other files", async () => {
  const css1 = "a { color: var(--acc|ent) }\n.card { margin: var(--gap) }\n";
  const s = await open(css, "file:///w/css/page.css", "css", css1, undefined, SITE);
  assert.deepEqual(places(await s.ask("definition")), ["css/base.css:1"]);
  assert.deepEqual(places(await s.ask("references")), ["css/base.css:1", "css/base.css:2", "css/page.css:1"]);
  assert.match((await s.ask("hover")).contents.value, /--accent: #f00 {2}\(base\.css:1\)/);
  const { changes } = await s.ask("rename", { newName: "--main" });
  assert.deepEqual(Object.keys(changes).sort(), ["file:///w/css/base.css", "file:///w/css/page.css"]);
  const at = { position: { line: 1, character: 3 } };
  assert.deepEqual(places(await s.ask("references", at)), ["css/base.css:2", "css/page.css:2", "index.html:2"]);
  const c = await open(css, "file:///w/css/page.css", "css", "a { color: var(|) }", undefined, SITE);
  assert.ok(labels(await c.ask("completion")).includes("--gap"));
});

test("SCSS: variables, mixins and partials", async () => {
  const files = {
    "_vars.scss": "$size: 1px;\n@mixin round($r) { border-radius: $r }\n%box { margin: 0 }\n",
    "main.scss": "",
  };
  const text = '@use "vars";\na { width: $si|ze; @include round(2px); $r: 1; height: $r; @extend %box; }\n';
  const s = await open(css, "file:///w/main.scss", "scss", text, undefined, files);
  const at = (character, line = 1) => s.ask("definition", { position: { line, character } });
  assert.deepEqual(places(await s.ask("definition")), ["_vars.scss:1"]);
  assert.deepEqual(places(await at(32)), ["_vars.scss:2"]);
  assert.deepEqual(places(await at(unmark(text.split("\n")[1]).text.indexOf("%box") + 1)), ["_vars.scss:3"]);
  assert.deepEqual(places(await at(8, 0)), ["_vars.scss:1"]);
  // `$r` is this rule's own
  assert.deepEqual(places(await at(unmark(text.split("\n")[1]).text.lastIndexOf("$r") + 1)), ["main.scss:2"]);
  const c = await open(css, "file:///w/main.scss", "scss", "a { @include r| }", undefined, files);
  assert.ok(labels(await c.ask("completion")).includes("round"));
});

test("HTML: classes, ids and files of the folder", async () => {
  const s = await open(html, "file:///w/index.html", "html", SITE["index.html"].replace("card", "ca|rd"), undefined, SITE);
  assert.deepEqual(places(await s.ask("definition")), ["css/base.css:2"]);
  assert.deepEqual(places(await s.ask("references")), ["css/base.css:2", "index.html:2"]);
  assert.deepEqual(places(await s.ask("definition", { position: { line: 0, character: 38 } })), ["css/base.css:1"]);
  assert.deepEqual(places(await s.ask("definition", { position: { line: 2, character: 8 } })), ["css/base.css:2"]);
  const c = await open(html, "file:///w/a.html", "html", '<div class="wide |">', undefined, SITE);
  assert.deepEqual(labels(await c.ask("completion")).sort(), ["card", "item"]);
  const f = await open(html, "file:///w/a.html", "html", '<img src="img/|">', undefined, SITE);
  assert.ok(labels(await f.ask("completion")).includes("a.png"));
});

test("a schema that is a file of the folder", async () => {
  const files = { "schema/a.json": JSON.stringify(SCHEMA) };
  const j = await open(json, "file:///w/x.json", "json", '{"$schema": "./schema/a.json", "mode": 1}', undefined, files);
  assert.match((await j.diagnostics).map((d) => d.message).join(), /not accepted|Incorrect type/);
  const t = await open(toml, "file:///w/x.toml", "toml", "#:schema ./schema/a.json\nmode = 1\n", undefined, files);
  assert.equal((await t.diagnostics).length, 1);
});

// ----- TypeScript --------------------------------------------------------------

const APP = {
  "tsconfig.json": '{ "compilerOptions": { "strict": true, "target": "es2022", "module": "esnext", "moduleResolution": "bundler" }, "include": ["src"] }',
  "src/shape.ts": "export interface Shape { area(): number }\nexport function sum(shapes: Shape[]): number {\n  return shapes.reduce((n, s) => n + s.area(), 0);\n}\n",
  "src/main.ts": "",
  "src/other.ts": 'import { sum } from "./shape";\nsum([]);\n',
  "node_modules/kit/package.json": '{ "name": "kit", "types": "lib/index.d.ts" }',
  "node_modules/kit/lib/index.d.ts": 'export { Tool } from "./tool";\n',
  "node_modules/kit/lib/tool.d.ts": "export declare class Tool { run(times: number): string }\n",
};

test("TypeScript: types from other files and from packages", async () => {
  const text = 'import { sum } from "./shape";\nimport { Tool } from "kit";\nconst a: string = su|m([]);\nnew Tool().run("x");\n';
  const s = await open(typescript, "file:///w/src/main.ts", "typescript", text, undefined, APP);
  const found = (await s.diagnostics).filter((d) => d.severity === 1).map((d) => [d.range.start.line, d.code]);
  assert.deepEqual(found, [[2, 2322], [3, 2345]]);
  assert.deepEqual(places(await s.ask("definition")), ["src/shape.ts:2"]);
  assert.deepEqual(places(await s.ask("references")),
    ["src/main.ts:1", "src/main.ts:3", "src/other.ts:1", "src/other.ts:2", "src/shape.ts:2"]);
  assert.match((await s.ask("hover")).contents.value, /sum\(shapes: Shape\[\]\): number/);
  assert.deepEqual(places(await s.ask("definition", { position: { line: 3, character: 12 } })), ["node_modules/kit/lib/tool.d.ts:1"]);
  const { changes } = await s.ask("rename", { newName: "total" });
  // only here: the import gets another name
  assert.deepEqual(Object.values(changes).flat().map((e) => e.newText), ["sum as total", "total"]);
  const o = await open(typescript, "file:///w/src/shape.ts", "typescript", APP["src/shape.ts"].replace("sum", "su|m"), undefined,
    { ...APP, "src/main.ts": 'import { sum } from "./shape";\n' });
  assert.equal(Object.keys((await o.ask("rename", { newName: "total" })).changes).length, 3);
  const all = await s.request("workspace/symbol", { query: "sum" });
  assert.deepEqual(places(all.map((x) => x.location)), ["src/shape.ts:2"]);
  const moved = await s.request("workspace/willRenameFiles", {
    files: [{ oldUri: "file:///w/src/shape.ts", newUri: "file:///w/src/form.ts" }],
  });
  assert.deepEqual(Object.values(moved.changes).flat().map((e) => e.newText), ["./form", "./form"]);
});

test("TypeScript: completion imports what it needs", async () => {
  const s = await open(typescript, "file:///w/src/main.ts", "typescript", "const a = 1;\nsu|", undefined, APP);
  const item = (await s.ask("completion")).items.find((i) => i.label === "sum");
  const { additionalTextEdits, detail } = await s.request("completionItem/resolve", item);
  assert.match(detail, /function sum/);
  assert.match(additionalTextEdits[0].newText, /import \{ sum \} from "\.\/shape"/);
});

test("TypeScript: a folder without its packages", async () => {
  const files = { "a.tsx": "", "b.css": "" };
  const text = 'import React, { useState } from "react";\nimport "./b.css";\nimport x from "./gone";\nexport const A = () => { const [n, set] = useState(0); return <p onClick={(e) => set(n + 1)}>{n}{x}</p>; };\nprocess.exit();\nconst n: number = "1";\n';
  const s = await open(typescript, "file:///w/a.tsx", "typescriptreact", text, undefined, files);
  const found = (await s.diagnostics).filter((d) => d.severity === 1).map((d) => d.range.start.line);
  assert.deepEqual(found, [2, 5]);
});

test("JavaScript: single documents and plain scripts", async () => {
  const s = await open(typescript, "file:///a.js", "javascript", "/** @param {string} a */\nfunction f(a) { return a.length }\nf(|1);\nlet x = ;\n");
  assert.deepEqual((await s.diagnostics).filter((d) => d.severity === 1).map((d) => d.range.start.line), [3]);
  const help = await s.ask("signatureHelp");
  assert.equal(help.signatures[0].label, "f(a: string): number");
  const files = { "a.js": "function shared() {}\n", "b.js": "" };
  const p = await open(typescript, "file:///w/b.js", "javascript", "sha|red();\n", undefined, files);
  assert.deepEqual(places(await p.ask("definition")), ["a.js:1"]);
  const f = await open(typescript, "file:///a.js", "javascript", "function  a( ){\nreturn 1}");
  assert.equal(apply(f.text, await f.ask("formatting", { options: { tabSize: 2, insertSpaces: true } })),
    "function a() {\n  return 1\n}");
});

test("files that change are read again", async () => {
  const files = { "a.css": ":root { --x: 1px }", "b.css": "" };
  const s = await open(css, "file:///w/b.css", "css", "a { top: var(--|y) }", undefined, files);
  assert.equal(await s.ask("definition"), null);
  files["c.css"] = "\n:root { --y: 1px }";
  s.notify("nex/changed", {});
  await new Promise((resolve) => setTimeout(resolve, 500));
  assert.deepEqual(places(await s.ask("definition")), ["c.css:2"]);
});

test("a method that every object has is not a method of the server", async () => {
  const s = await open(json, "file:///a.json", "json", "{}");
  for (const method of ["constructor", "toString", "__proto__"]) {
    await assert.rejects(s.request(method, {}), { message: `${method} is not supported` });
    s.notify(method, {});
  }
});
