// Finds out what the web app needs to start: runs the copy of it that notes
// which functions run (`nex-split instrument`) in Chrome, and writes a byte
// for each function: 1 when it ran (docs/WEB_PARTS.md).
//
//   node parts-profile.mjs <app folder> <instrumented .wasm> <profile>

import { writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { browse, findChrome, serve, useApp } from "./browser.mjs";

// `--has-chrome`: only says whether there is one, by its exit code.
if (process.argv[2] === "--has-chrome") process.exit(findChrome() ? 0 : 1);

const [folder, wasm, out] = process.argv.slice(2).map((path) => resolve(path));

// The visits: a first one, one that finds the documents of the one before,
// one with the light colours of the system, and a phone.
const VISITS = [
  { name: "first visit", fresh: true },
  { name: "second visit" },
  { name: "light", fresh: true, light: true },
  { name: "phone", fresh: true, phone: true },
];

const chrome = findChrome();
if (!chrome) {
  console.error("parts-profile.mjs: no Chrome found (put it on the PATH)");
  process.exit(1);
}
const server = await serve(dirname(folder), { "/app/notepadex_bg.wasm": wasm });
const browser = await browse(chrome);
const used = [];
const errors = [];
browser.on("Runtime.exceptionThrown", (e) =>
  errors.push(e.exceptionDetails.exception?.description ?? e.exceptionDetails.text));
try {
  await browser.tab("Page.addScriptToEvaluateOnNewDocument", {
    source: `{
      const instantiate = WebAssembly.instantiate;
      WebAssembly.instantiate = async (...of) => {
        const made = await instantiate.apply(WebAssembly, of);
        const { exports } = made.instance ?? made;
        if (exports["nex:used"]) globalThis.usedFunctions = exports["nex:used"];
        return made;
      };
      globalThis.appState = new Promise((done) => {
        addEventListener("notepadex-ready", () => done("ready"));
        addEventListener("notepadex-failed", () => done("failed"));
        setTimeout(() => done("too slow"), 60000);
      });
    }`,
  });
  for (const visit of VISITS) {
    if (visit.fresh) {
      await browser.tab("Storage.clearDataForOrigin", { origin: server.address, storageTypes: "all" });
    }
    await browser.tab("Emulation.setDeviceMetricsOverride", {
      width: visit.phone ? 390 : 1280,
      height: visit.phone ? 844 : 800,
      deviceScaleFactor: visit.phone ? 3 : 1,
      mobile: Boolean(visit.phone),
    });
    await browser.tab("Emulation.setTouchEmulationEnabled", { enabled: Boolean(visit.phone) });
    await browser.tab("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-color-scheme", value: visit.light ? "light" : "dark" }],
    });
    const loaded = new Promise((done) => browser.on("Page.loadEventFired", done));
    await browser.tab("Page.navigate", { url: `${server.address}/app/` });
    await loaded;
    const state = await browser.value("appState");
    if (state !== "ready") throw new Error(`the app did not start (${visit.name}): ${state}`);
    await useApp(browser);
    // What the app does when it is closed: a page on its way out cannot fetch
    // a part any more, and this is where unsaved work is stored.
    await browser.value(`void dispatchEvent(new Event("beforeunload", { cancelable: true }))`);
    if (errors.length) throw new Error(`the app failed (${visit.name}): ${errors[0]}`);
    const bytes = Buffer.from(
      await browser.value(`(() => {
        const bytes = new Uint8Array(usedFunctions.buffer);
        let text = "";
        for (let i = 0; i < bytes.length; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768));
        return btoa(text);
      })()`),
      "base64",
    );
    let more = 0;
    bytes.forEach((byte, i) => {
      if (byte && !used[i]) more++;
      used[i] = used[i] || byte ? 1 : 0;
    });
    console.log(`  ${visit.name}: ${more} functions${used.length && visit !== VISITS[0] ? " more" : ""}`);
  }
} finally {
  await browser.close();
  server.close();
}
writeFileSync(out, Uint8Array.from(used));
