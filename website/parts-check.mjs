// Starts the web app that build-app.sh has split into parts, uses it a
// little, and checks that it neither fails nor waits for a part
// (docs/WEB_PARTS.md).
//
//   node parts-check.mjs <app folder>

import { readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { browse, findChrome, serve, useApp } from "./browser.mjs";

const folder = resolve(process.argv[2]);
const [id] = readdirSync(join(folder, "parts"));
const parts = readdirSync(join(folder, "parts", id)).length;

const server = await serve(dirname(folder));
const browser = await browse(findChrome());
const errors = [];
try {
  browser.on("Runtime.exceptionThrown", (e) =>
    errors.push(e.exceptionDetails.exception?.description ?? e.exceptionDetails.text));
  await browser.tab("Emulation.setDeviceMetricsOverride", {
    width: 1280, height: 800, deviceScaleFactor: 1, mobile: false,
  });
  await browser.tab("Page.addScriptToEvaluateOnNewDocument", {
    source: `{
      globalThis.waitedFor = [];
      const open = XMLHttpRequest.prototype.open;
      XMLHttpRequest.prototype.open = function (method, url, ...rest) {
        if (String(url).includes("/parts/")) waitedFor.push(String(url));
        return open.call(this, method, url, ...rest);
      };
      const within = (event) => new Promise((done) => {
        addEventListener(event, () => done(true));
        setTimeout(() => done(false), 60000);
      });
      globalThis.appReady = within("notepadex-ready");
      globalThis.appComplete = within("notepadex-complete");
    }`,
  });
  await browser.tab("Page.navigate", { url: `${server.address}/app/` });
  await new Promise((done) => browser.on("Page.loadEventFired", done));
  if (!(await browser.value("appReady"))) throw new Error("the app did not start");
  const waited = await browser.value("waitedFor");
  if (!(await browser.value("appComplete"))) throw new Error("not all parts were loaded");
  await useApp(browser);
  if (errors.length) throw new Error(`the app failed: ${errors[0]}`);
  // Not wrong, but the start is slower than it could be: the profile missed
  // something.
  for (const url of waited) console.warn(`parts-check.mjs: the start waited for ${url}`);
  const start = statSync(join(folder, "notepadex_bg.wasm")).size;
  console.log(`parts-check.mjs: the app starts with ${(start / 1e6).toFixed(1)} MB, then loads ${parts} parts`);
} catch (err) {
  console.error(`parts-check.mjs: ${err.message}`);
  process.exitCode = 1;
} finally {
  await browser.close();
  server.close();
}
