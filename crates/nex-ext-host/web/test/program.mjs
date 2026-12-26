// The stand-in for Node.js runs a small language server. It takes the place
// of the globals of Node.js, so this is a program of its own: no test runner.

import assert from "node:assert/strict";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { Disk, pack } from "../src/disk.mjs";

const { exit } = process;
const print = process.stdout.write.bind(process.stdout);
// the sandbox has none
Object.defineProperty(crypto, "subtle", { value: undefined, configurable: true });
// and a browser's functions check what they are called on
for (const name of ["setTimeout", "clearTimeout", "setInterval", "clearInterval"]) {
  const real = globalThis[name];
  globalThis[name] = function (...args) {
    if (this !== undefined && this !== globalThis) throw new TypeError("Illegal invocation");
    return real(...args);
  };
}
const { framed, messages, startProgram } = await import(pathToFileURL(join(process.env.BUILT, "main.mjs")).href);

const home = "/.notepadex/work/test";
const files = {
  "node_modules/server/package.json": '{ "name": "server", "version": "1.2.3", "main": "main.js" }',
  "node_modules/server/main.js": `
    #!/usr/bin/env node
    const fs = require("fs");
    const path = require("node:path");
    const { greet } = require("words");
    const own = require("./package.json");
    let rest = Buffer.alloc(0);
    const send = (m) => { const t = JSON.stringify(m); process.stdout.write("Content-Length: " + Buffer.byteLength(t) + "\\r\\n\\r\\n" + t); };
    const does = {
      hello: async ([name]) => greet(name) + " " + own.version,
      file: async ([name]) => fs.readFileSync(path.join(process.cwd(), name), "utf8"),
      write: async () => { fs.writeFileSync(process.cwd() + "/new.txt", "x"); },
      late: async () => (await import("late")).answer,
      net: async () => (await fetch("https://example.com/")).text(),
      sum: async () => Buffer.from(await crypto.subtle.digest("SHA-256", new TextEncoder().encode("abc"))).toString("hex"),
      timers: async () => { const t = setTimeout(() => {}, 1e6); clearTimeout(t); const i = setInterval(() => {}, 1e6).unref(); clearInterval(i); },
      // what the page and the browser have is not there
      out: async () => [typeof importScripts, typeof WorkerGlobalScope, typeof document],
    };
    process.stdin.on("data", (chunk) => {
      rest = Buffer.concat([rest, chunk]);
      for (;;) {
        const m = /^Content-Length: (\\d+)\\r\\n\\r\\n/.exec(rest.toString("latin1"));
        if (!m || rest.length < m[0].length + +m[1]) return;
        const { id, method, params } = JSON.parse(rest.toString("utf8", m[0].length, m[0].length + +m[1]));
        rest = rest.subarray(m[0].length + +m[1]);
        if (method === "exit") process.exit(3);
        does[method](params).then((result) => send({ id, result: result ?? null }), (e) => send({ id, error: { code: e.code, message: e.message } }));
      }
    });
  `.trim(),
  // a module of the newer kind, which waits while it loads
  "node_modules/words/package.json": '{ "name": "words", "exports": { "import": "./no.mjs", "require": "./index.cjs" } }',
  "node_modules/words/index.cjs": 'exports.greet = (name) => `Žiť, ${name}`;',
  "node_modules/late/package.json": '{ "name": "late", "type": "module", "main": "index.js" }',
  "node_modules/late/index.js": 'import { readFile } from "node:fs/promises";\nconst text = await readFile("a.txt", "utf8");\nexport const answer = text.length;',
};

const disk = new Disk();
disk.makeFolder(home, true);
for (const [path, text] of Object.entries(files)) disk.place(`${home}/${path}`, text);
const units = ["server", "words", "late"].map((n) => pack(disk, home, `node_modules/${n}`));

const waiting = new Map();
const asked = [];
let end;
const ended = new Promise((resolve) => (end = resolve));
const receive = messages((text) => {
  const m = JSON.parse(text);
  waiting.get(m.id)(m);
});
const p = await startProgram(
  { units, home, argv: ["/usr/bin/node", `${home}/node_modules/server/main.js`], env: {}, cwd: "/proj", files: [["/proj/a.txt", "abc"]] },
  {
    write: (fd, bytes) => (fd === 1 ? receive(bytes) : print(bytes)),
    fetch: async (url) => (asked.push(String(url)), new Response("page")),
    ended: end,
  },
);
await p.run();

let last = 0;
const ask = (method, ...params) =>
  new Promise((resolve) => {
    waiting.set(++last, resolve);
    p.stdin.push(framed(JSON.stringify({ id: last, method, params })));
  });

try {
  assert.equal((await ask("hello", "ľudia")).result, "Žiť, ľudia 1.2.3");
  assert.equal((await ask("file", "a.txt")).result, "abc");
  assert.equal((await ask("file", "b.txt")).error.code, "ENOENT");
  // the project is there to read
  assert.ok((await ask("write")).error);
  assert.equal((await ask("late")).result, 3);
  assert.equal((await ask("net")).result, "page");
  assert.deepEqual(asked, ["https://example.com/"]);
  assert.equal((await ask("sum")).result, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  assert.equal((await ask("timers")).result, null);
  assert.deepEqual((await ask("out")).result, ["undefined", "undefined", "undefined"]);
  ask("exit");
  assert.match(await ended, /code 3/);
  print("ok: a program of npm runs, reads the project and ends\n");
  exit(0);
} catch (err) {
  print(`${err.stack}\n`);
  exit(1);
}
