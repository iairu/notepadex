// Chrome without any packages, for the build of the web app: a small web
// server for the built app, and the browser through its debugging pipe.

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { delimiter, extname, join, normalize, sep } from "node:path";

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".webmanifest": "application/manifest+json",
};

/** The Chrome or Chromium of this computer, or null. */
export function findChrome() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  const names = ["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "chrome"];
  const found = (process.env.PATH ?? "")
    .split(delimiter)
    .flatMap((dir) => names.map((name) => join(dir, name)));
  found.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/opt/pw-browsers/chromium");
  return found.find((path) => existsSync(path)) ?? null;
}

/**
 * Serves the folder `root` on this computer only. `instead` maps paths to
 * other files. Gives the address, the paths asked for, and `close()`.
 */
export async function serve(root, instead = {}) {
  const asked = [];
  const server = createServer(async (request, response) => {
    const path = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
    const file = normalize(join(root, path.endsWith("/") ? `${path}index.html` : path));
    asked.push(path);
    try {
      if (!file.startsWith(normalize(root) + sep)) throw new Error("outside");
      const bytes = await readFile(instead[path] ?? file);
      response.writeHead(200, {
        "Content-Type": TYPES[extname(file)] ?? "application/octet-stream",
        "Content-Length": bytes.length,
      });
      response.end(bytes);
    } catch {
      response.writeHead(404).end();
    }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return {
    address: `http://localhost:${server.address().port}`,
    asked,
    close: () => server.close(),
  };
}

/** Starts Chrome with a profile of its own and gives one tab of it. */
export async function browse(chrome) {
  const profile = mkdtempSync(join(tmpdir(), "notepadex-build-"));
  const program = spawn(
    chrome,
    [
      "--headless=new", "--remote-debugging-pipe", `--user-data-dir=${profile}`, "--no-sandbox",
      "--no-first-run", "--disable-extensions", "--disable-background-networking", "--lang=en-US",
      // WebGL without a graphics card
      "--use-angle=swiftshader", "--enable-unsafe-swiftshader", "about:blank",
    ],
    { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] },
  );
  const [, , , to, from] = program.stdio;
  const waiting = new Map();
  const listeners = [];
  let next = 1;
  let rest = "";
  from.setEncoding("utf8");
  from.on("data", (text) => {
    const messages = (rest + text).split("\0");
    rest = messages.pop();
    for (const message of messages.map((m) => JSON.parse(m))) {
      const call = waiting.get(message.id);
      if (call) {
        waiting.delete(message.id);
        if (message.error) call.fail(new Error(message.error.message));
        else call.done(message.result);
      } else {
        for (const listener of listeners) listener(message);
      }
    }
  });
  const ended = (why) => {
    for (const call of waiting.values()) call.fail(new Error(`Chrome ended: ${why}`));
    waiting.clear();
  };
  program.on("error", (err) => ended(err.message));
  program.on("exit", (code) => ended(code));
  to.on("error", () => {});

  const send = (method, params = {}, sessionId) =>
    new Promise((done, fail) => {
      const id = next++;
      waiting.set(id, { done, fail });
      to.write(`${JSON.stringify({ id, method, params, sessionId })}\0`);
    });
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const tab = (method, params) => send(method, params, sessionId);
  await tab("Page.enable");
  await tab("Runtime.enable");

  return {
    tab,
    on: (method, f) => listeners.push((m) => m.method === method && f(m.params)),
    /** The value of an expression in the page; promises are waited for. */
    async value(expression) {
      const { result, exceptionDetails } = await tab("Runtime.evaluate", {
        expression,
        awaitPromise: true,
        returnByValue: true,
      });
      if (exceptionDetails) {
        throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      }
      return result.value;
    },
    async close() {
      const gone = new Promise((done) => program.once("exit", done));
      // Chrome ends its other processes too, which a signal does not wait for.
      send("Browser.close").catch(() => {});
      const late = setTimeout(() => program.kill("SIGKILL"), 10_000);
      await gone;
      clearTimeout(late);
      try {
        rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
      } catch (err) {
        // A folder left in the temporary files is no reason to stop a build.
        console.warn(`warning: ${err.message}`);
      }
    },
  };
}

/** Uses the app a little: what a person does in the first seconds. */
export async function useApp(browser) {
  const pause = (ms) => new Promise((done) => setTimeout(done, ms));
  const { tab } = browser;
  const mouse = async (type, x, y) => {
    await tab("Input.dispatchMouseEvent", {
      type, x, y, button: type === "mouseMoved" ? "none" : "left", clickCount: 1,
    });
    await pause(120);
  };
  const click = async (x, y) => {
    await mouse("mouseMoved", x, y);
    await mouse("mousePressed", x, y);
    await mouse("mouseReleased", x, y);
  };
  const key = async (key, code, modifiers = 0) => {
    const of = { key, code: key.length === 1 ? `Key${key.toUpperCase()}` : key, windowsVirtualKeyCode: code, modifiers };
    await tab("Input.dispatchKeyEvent", { type: "rawKeyDown", ...of });
    await tab("Input.dispatchKeyEvent", { type: "keyUp", ...of });
    await pause(60);
  };
  await pause(1000);
  await click(500, 350);
  for (const letter of "The first line, 12 (words) of a note.") {
    await tab("Input.dispatchKeyEvent", { type: "keyDown", key: letter, text: letter });
    await tab("Input.dispatchKeyEvent", { type: "keyUp", key: letter });
  }
  const CTRL = 2;
  const SHIFT = 8;
  await key("Enter", 13);
  for (const [name, code] of [["ArrowUp", 38], ["ArrowLeft", 37], ["End", 35], ["Backspace", 8]]) {
    await key(name, code);
  }
  await key("ArrowLeft", 37, SHIFT);
  await key("a", 65, CTRL);
  await key("z", 90, CTRL);
  await key("y", 89, CTRL);
  await tab("Input.dispatchMouseEvent", { type: "mouseWheel", x: 500, y: 350, deltaX: 0, deltaY: 120 });
  // the File menu, open and closed, and the first buttons of the toolbar
  await click(14, 46);
  await key("Escape", 27);
  for (let x = 12; x < 140; x += 24) await mouse("mouseMoved", x, 72);
  await mouse("mouseMoved", 500, 400);
  // long enough for what the app does every few seconds
  await pause(6000);
}
