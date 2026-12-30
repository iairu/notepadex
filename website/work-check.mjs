// Opens a long document in the built web app, types in it and searches it,
// and checks that workers (static/app/work.js) parse and search it while the
// page goes on.
//
//   node work-check.mjs <app folder>

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { browse, findChrome, serve } from "./browser.mjs";

const folder = resolve(process.argv[2]);
const pause = (ms) => new Promise((done) => setTimeout(done, ms));
const files = mkdtempSync(join(tmpdir(), "notepadex-work-"));
const long = join(files, "long.rs");
writeFileSync(long, '/// Item\npub fn item(v: &[u32]) -> usize {\n    // a note\n    v.len() + "text".len()\n}\n\n'.repeat(30_000));

const server = await serve(dirname(folder));
const browser = await browse(findChrome());
const { tab, value } = browser;
try {
  await tab("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await tab("Page.addScriptToEvaluateOnNewDocument", {
    source: `{
      // how often each worker answered, and why one ended
      globalThis.answers = { syntax: 0, search: 0 };
      globalThis.gone = "";
      globalThis.Worker = class extends Worker {
        constructor(url, options) {
          super(url, options);
          if (!String(url).includes("work.js")) return;
          this.addEventListener("message", ({ data }) => {
            if (data.answer) answers[options.name] += 1;
            gone ||= data.gone ?? "";
          });
          this.addEventListener("error", (e) => (gone ||= e.message || "it could not be loaded"));
        }
      };
      globalThis.complete = new Promise((done) => {
        addEventListener("notepadex-complete", done);
        setTimeout(done, 60000);
      });
      let last = performance.now();
      globalThis.longest = 0;
      setInterval(() => {
        const now = performance.now();
        longest = Math.max(longest, now - last);
        last = now;
      }, 5);
    }`,
  });
  await tab("Page.navigate", { url: `${server.address}/app/` });
  await new Promise((done) => browser.on("Page.loadEventFired", done));
  await value("complete.then(() => true)");

  const type = async (text) => {
    for (const key of text) {
      await tab("Input.dispatchKeyEvent", { type: "keyDown", key, text: key });
      await tab("Input.dispatchKeyEvent", { type: "keyUp", key });
      await pause(60);
    }
  };
  const press = async (key, code, windowsVirtualKeyCode, modifiers) => {
    const of = { key, code, windowsVirtualKeyCode, modifiers };
    await tab("Input.dispatchKeyEvent", { type: "rawKeyDown", ...of });
    await tab("Input.dispatchKeyEvent", { type: "keyUp", ...of });
  };
  /** Waits until a worker has answered once more than `before`. */
  const answered = async (name, before) => {
    for (const until = Date.now() + 30_000; ; await pause(100)) {
      const gone = await value("gone");
      if (gone) throw new Error(`a worker ended: ${gone}`);
      if ((await value(`answers.${name}`)) > before) return;
      if (Date.now() > until) throw new Error(`the worker "${name}" did not answer`);
    }
  };

  const data = { items: [], files: [long], dragOperationsMask: 1 };
  for (const type of ["dragEnter", "dragOver", "drop"]) {
    await tab("Input.dispatchDragEvent", { type, x: 600, y: 400, data });
    await pause(100);
  }
  // the tree, and the colours
  await answered("syntax", 1);
  for (const type of ["mousePressed", "mouseReleased"]) {
    await tab("Input.dispatchMouseEvent", { type, x: 600, y: 300, button: "left", clickCount: 1 });
  }
  await pause(500);
  const before = await value("answers.syntax");
  await value("longest = 0");
  await type("let a = 1; // more");
  await answered("syntax", before);
  const typing = await value("longest");
  await press("f", "KeyF", 70, 2);
  await pause(1000);
  await value("longest = 0");
  await type("nowhere");
  await press("Enter", "Enter", 13, 0);
  await answered("search", 0);
  const finding = await value("longest");
  if (Math.max(typing, finding) > 5000) throw new Error(`the page stood still for ${typing} and ${finding} ms`);
  console.log(
    "work-check.mjs: workers parsed and searched a long document, meanwhile the page stood still " +
      `for ${typing.toFixed(0)} ms at most while typing in it, ${finding.toFixed(0)} ms while searching`,
  );
} catch (err) {
  console.error(`work-check.mjs: ${err.message}`);
  process.exitCode = 1;
} finally {
  await browser.close();
  server.close();
  rmSync(files, { recursive: true, force: true });
}
