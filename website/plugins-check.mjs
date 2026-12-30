// Starts the built web app with two NotepadEX plugins, the sample and one
// that never comes back, and checks that both run in workers, that the page
// goes on meanwhile and that the second is ended after its 10 seconds.
//
//   node plugins-check.mjs <app folder>

import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { browse, findChrome, serve } from "./browser.mjs";

const folder = resolve(process.argv[2]);
const sample = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../plugins/todo-lens/todo-lens.wasm"));

/** A plugin whose nex_event is an endless loop. */
function endless() {
  // (every length here is less than 128, or written in two bytes)
  const sized = (bytes) => [(bytes.length & 127) | 128, bytes.length >> 7, ...bytes];
  const text = (s) => [s.length, ...Buffer.from(s)];
  const manifest = 'id = "endless"\nname = "Endless"\nversion = "1.0.0"\napi = 1\nstartup = true\n';
  const section = (id, bytes) => [id, ...sized(bytes)];
  return Buffer.from([
    ...Buffer.from("\0asm\x01\0\0\0", "latin1"),
    // the types (i32) -> i32 and (i32, i32) -> ()
    ...section(1, [2, 0x60, 1, 0x7f, 1, 0x7f, 0x60, 2, 0x7f, 0x7f, 0]),
    ...section(3, [2, 0, 1]),
    ...section(5, [1, 0, 1]),
    ...section(7, [3, ...text("memory"), 2, 0, ...text("nex_alloc"), 0, 0, ...text("nex_event"), 0, 1]),
    // i32.const 1024; and loop, br 0
    ...section(10, [2, 5, 0, 0x41, 0x80, 8, 0x0b, 7, 0, 0x03, 0x40, 0x0c, 0, 0x0b, 0x0b]),
    ...section(0, [...text("nex:plugin"), ...Buffer.from(manifest)]),
  ]);
}

const may = ["documents:read", "documents:write"];
const kept = {
  "plugins.json": JSON.stringify({
    "todo-lens": { enabled: true, asked: may, granted: may },
    endless: { enabled: true, asked: [], granted: [] },
  }),
  "todo-lens.wasm": sample.toString("base64"),
  "endless.wasm": endless().toString("base64"),
};

const server = await serve(dirname(folder));
const browser = await browse(findChrome());
try {
  await browser.tab("Page.addScriptToEvaluateOnNewDocument", {
    source: `{
      for (const [name, text] of Object.entries(${JSON.stringify(kept)})) {
        localStorage.setItem("notepadex:wasm-plugins/" + name, text);
      }
      // [what, milliseconds] of each worker of a plugin
      globalThis.pluginWorkers = [];
      globalThis.Worker = class extends Worker {
        constructor(url, options) {
          super(url, options);
          if (!String(url).includes("plugin-worker.js")) return;
          this.seen = [];
          pluginWorkers.push(this.seen);
          this.addEventListener("message", (e) => this.seen.push([e.data[0], performance.now()]));
        }
        postMessage(message, move) {
          this.seen?.push([message.reply ? "reply" : message.event ? "event" : "start", performance.now()]);
          super.postMessage(message, move);
        }
        terminate() {
          this.seen?.push(["ended", performance.now()]);
          super.terminate();
        }
      };
      // the longest time the page stood still, once the app runs
      globalThis.longest = 0;
      addEventListener("notepadex-complete", () => {
        let last = performance.now();
        setInterval(() => {
          const now = performance.now();
          longest = Math.max(longest, now - last);
          last = now;
        }, 20);
      });
    }`,
  });
  await browser.tab("Page.navigate", { url: `${server.address}/app/` });
  const until = Date.now() + 90_000;
  let workers;
  do {
    if (Date.now() > until) throw new Error(`a plugin that never comes back was not ended: ${JSON.stringify(workers)}`);
    await new Promise((done) => setTimeout(done, 500));
    workers = (await browser.value("globalThis.pluginWorkers")) ?? [];
  } while (!workers.some((w) => w.at(-1)?.[0] === "ended"));

  const at = (worker, what) => worker.find(([kind]) => kind === what)?.[1];
  const ended = workers.find((w) => w.at(-1)[0] === "ended");
  const lens = workers.find((w) => w !== ended);
  const took = at(ended, "ended") - at(ended, "event");
  if (!(took > 9000)) throw new Error(`it was ended after ${took} ms: ${JSON.stringify(ended)}`);
  if (!lens || !at(lens, "done")) throw new Error(`the sample did not run: ${JSON.stringify(lens)}`);
  const longest = await browser.value("longest");
  if (longest > 5000) throw new Error(`the page stood still for ${longest} ms`);
  const calls = lens.filter(([kind]) => kind === "call").length;
  console.log(
    `plugins-check.mjs: the sample made ${calls} calls in ${(at(lens, "done") - at(lens, "event")).toFixed(0)} ms, ` +
      `an endless loop was ended after ${(took / 1000).toFixed(1)} s, the page stood still for ${longest.toFixed(0)} ms at most`,
  );
} catch (err) {
  console.error(`plugins-check.mjs: ${err.message}`);
  process.exitCode = 1;
} finally {
  await browser.close();
  server.close();
}
