// The servers that run in the web app in place of programs, each as its
// bundled script in a worker.

import assert from "node:assert/strict";
import { test } from "node:test";
import { labels, outline, places, said, start } from "./worker.mjs";

/** Runs `body` with a server, and ends it. */
const served = (name, script, options, body) => test(name, { timeout: 40000 }, async () => {
  const s = await start(script, options);
  try {
    await body(s);
  } finally {
    s.stop();
  }
});
const found = (list) => list.map((m) => `${m.range.start.line + 1}: ${m.message.split("\n")[0]}`);

served("python: types over the folder", "python", {
  file: "main.py", language: "python",
  files: { "main.py": "from shapes.box import Box\nb = Box(1)\nb.are¦a()\nn: str = b.area()\n", "shapes/__init__.py": "", "shapes/box.py": "class Box:\n    def __init__(self, w: int): self.w = w\n    def area(self) -> int:\n        \"\"\"How large.\"\"\"\n        return self.w\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /^4: .*"int" is not assignable to .*"str"/m);
  assert.deepEqual(places(await s.ask("definition")), ["shapes/box.py:3"]);
  assert.match(said(await s.ask("hover")), /How large/);
  assert.ok(labels(await s.ask("completion")).includes("area"));
  // `str` is in no file of the folder
  assert.deepEqual(await s.request("textDocument/definition", { textDocument: { uri: s.uri }, position: { line: 3, character: 4 } }), []);
  // a file that comes later
  s.files["shapes/ring.py"] = "def ring() -> int: return 1\n";
  s.send({ method: "nex/changed" });
  s.send({ method: "textDocument/didChange", params: { textDocument: { uri: s.uri, version: 2 }, contentChanges: [{ text: "from shapes.ring import ring\nx: str = ring()\n" }] } });
  assert.match(found(await s.mistakes((l) => /^2: .*"int"/m.test(found(l).join("\n")))).join("\n"), /"str"/);
});

served("ruff: checks and formats", "ruff", {
  file: "a.py", language: "python", files: { "a.py": "import os\nx = {  'a':1 }\n", "ruff.toml": "[format]\nquote-style = \"single\"\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join(), /^1: .*os/);
  assert.match((await s.ask("formatting", { options: { tabSize: 4, insertSpaces: true } }))[0].newText, /\{'a': 1\}/);
});

served("yaml: starts as a web worker, finds a mistake", "yaml", {
  file: "a.yaml", language: "yaml", files: { "a.yaml": "a: [1, 2\nb: 3\n" }, folder: false,
}, async (s) => {
  assert.ok(s.capabilities.completionProvider);
  assert.deepEqual((await s.mistakes()).map((m) => m.severity), [1]);
});

served("bash: definitions in files that are read in", "bash", {
  file: "a.sh", language: "shellscript", files: { "a.sh": "#!/bin/bash\nsource ./b.sh\ngr¦eet you\n", "b.sh": "greet() {\n  echo \"$1\"\n}\n" },
}, async (s) => {
  assert.deepEqual(places(await s.ask("definition")), ["b.sh:1"]);
  assert.ok(labels(await s.ask("completion")).length > 0);
});

served("prisma: a model that is not there", "prisma", {
  file: "schema.prisma", language: "prisma", settings: { prisma: { enableDiagnostics: true } },
  files: { "schema.prisma": "datasource db {\n  provider = \"sqlite\"\n}\n\nmodel User {\n  id Int @id\n  posts Pos¦t[]\n}\n" },
}, async (s) => assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /7: .*Post/));

served("prisma: a file by itself", "prisma", {
  file: "schema.prisma", language: "prisma", settings: { prisma: { enableDiagnostics: true } }, folder: false,
  files: { "schema.prisma": "model User {\n  id Int @id\n  posts Post[]\n}\n" },
}, async (s) => assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /3: .*Post/));

served("elm: definitions without the network", "elm", {
  file: "src/Main.elm", language: "elm",
  files: {
    "elm.json": JSON.stringify({ type: "application", "source-directories": ["src"], "elm-version": "0.19.1", dependencies: { direct: {}, indirect: {} }, "test-dependencies": { direct: {}, indirect: {} } }),
    "src/Main.elm": "module Main exposing (..)\n\nimport Shape exposing (size)\n\n\nmain =\n    si¦ze 1\n", "src/Shape.elm": "module Shape exposing (size)\n\n\nsize a =\n    a\n",
  },
}, async (s) => assert.deepEqual(places(await s.ask("definition")), ["src/Shape.elm:4"]));

served("dockerfile: hover and mistakes", "dockerfile", {
  file: "Dockerfile", language: "dockerfile", files: { Dockerfile: "FROM alpine\nWORK¦DIR /a\nCOPYY a b\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join(), /^3: Unknown instruction/);
  assert.match(said(await s.ask("hover")), /working directory/i);
});

served("markdown: links to files and headings", "markdown", {
  file: "a.md", language: "markdown", files: { "a.md": "# Start\n\n[b](b.md#on¦e) and [no](c.md)\n", "b.md": "# Other\n\n## One\n" },
}, async (s) => {
  assert.deepEqual(places(await s.ask("definition")), ["b.md:3"]);
  assert.match(found(await s.mistakes((l) => l.length > 0)).join(), /^3: .*c\.md/);
});

served("graphql: a query against the schema of the folder", "graphql", {
  file: "q.graphql", language: "graphql", files: { "q.graphql": "query {\n  user { na¦me nothing }\n}\n", "schema.graphql": "type Query { user: User }\ntype User { \"The name.\" name: String }\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join(), /^2: .*nothing/);
  assert.match(said(await s.ask("hover")), /The name/);
});

served("xml: checked against its schema", "xml", {
  file: "a.xml", language: "xml",
  files: {
    "a.xml": "<box xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"box.xsd\">\n  <¦width>wide</width>\n</box>\n",
    "box.xsd": "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\"><xs:element name=\"box\"><xs:complexType><xs:sequence><xs:element name=\"width\" type=\"xs:int\"/></xs:sequence></xs:complexType></xs:element></xs:schema>\n",
  },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join(), /^2: .*(int|wide)/);
  assert.equal(outline(await s.ask("documentSymbol")), "box(width)");
});

served("vue: types in the template", "vue", {
  file: "A.vue", language: "vue",
  files: { "A.vue": "<script setup lang=\"ts\">\nimport { size } from './b'\nconst n: string = size()\n</script>\n<template><p>{{ si¦ze() }}</p></template>\n", "b.ts": "export function size(): number { return 1 }\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /3: Type 'number' is not assignable to type 'string'/);
  assert.deepEqual(places(await s.ask("definition")), ["b.ts:1"]);
});

served("svelte: types and definitions", "svelte", {
  file: "A.svelte", language: "svelte",
  files: { "A.svelte": "<script lang=\"ts\">\n  import { size } from './b';\n  const n: string = size();\n</script>\n<p>{si¦ze()}</p>\n", "b.ts": "export function size(): number { return 1 }\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /3: Type 'number' is not assignable to type 'string'/);
  assert.deepEqual(places(await s.ask("definition")), ["b.ts:1"]);
});

served("astro: types and definitions", "astro", {
  file: "A.astro", language: "astro",
  files: { "A.astro": "---\nimport { size } from './b';\nconst n: string = size();\n---\n<p>{si¦ze()}</p>\n", "b.ts": "export function size(): number { return 1 }\n" },
}, async (s) => {
  assert.match(found(await s.mistakes((l) => l.length > 0)).join("\n"), /3: Type 'number' is not assignable to type 'string'/);
  assert.deepEqual(places(await s.ask("definition")), ["b.ts:1"]);
});

for (const [language, file, wrong, right] of [
  ["php", "a.php", "<?php\nfunction f( { }\n", "<?php\nfunction f(int|string $a = 1): ?int { return $a |> strlen(...); }\n"],
  ["ruby", "a.rb", "def f\n  1 +\nend\n", "def f = it.then { _1 }\n"],
  ["lua", "a.lua", "local x = = 1\n", "local x <const> = 1 // 2\ngoto done\n::done::\n"],
  ["go", "a.go", "package a\n\nfunc f( {\n", "package a\n\nfunc f[T any](a T) T { return a }\n"],
]) {
  served(`${language}: a mistake in the syntax`, "syntax", { file, language, files: { [file]: wrong } }, async (s) =>
    assert.ok((await s.mistakes((l) => l.length > 0)).length));
  served(`${language}: no mistake`, "syntax", { file, language, files: { [file]: right } }, async (s) =>
    assert.deepEqual(found(await s.mistakes()), []));
}
