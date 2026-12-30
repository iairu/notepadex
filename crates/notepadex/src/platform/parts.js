// The parts of the web app that are loaded after it has started
// (platform/parts.rs, crates/nex-split, docs/WEB_PARTS.md).
//
// The build takes everything out of notepadex_bg.wasm that the app does not
// need to start and puts it into parts/<id>/<n>.wasm. Once the app is up,
// they are fetched one after the other. When a tool is used before its part
// is there, the code of the app calls `loadPart`, which cannot wait for a
// promise: it fetches and starts the part while the page stands still.
//
// The id is a hash of the app and its parts, so that an app that is still
// open never gets the parts of a newer one.

/** What several parts use; it comes before any other. */
const SHARED = 0;

// The parts that are compiled: a worker (web_work.js) is handed those of the
// page, and need not fetch them again.
const compiled = (globalThis.notepadexParts ??= []);

let app = null;
let id = "";
let count = 0;

const isLoaded = (n) => app[`nex:part${n}`].value !== 0;

function partUrl(n) {
  return new URL(`parts/${id}/${n}.wasm`, globalThis.document?.baseURI ?? location.href);
}

/** The app's exports, before anything else is done with it. */
export function startParts(exports) {
  app = exports;
  const names = Object.keys(exports);
  id = names.find((n) => n.startsWith("nex:id:"))?.slice(7) ?? "";
  count = names.filter((n) => /^nex:part\d+$/.test(n)).length;
  // (a worker loads only those that it uses)
  if (globalThis.window) window.addEventListener("notepadex-ready", fetchParts, { once: true });
}

function start(n, module) {
  if (isLoaded(n)) return;
  new WebAssembly.Instance(module, { nex: app });
  compiled[n] = module;
  app[`nex:part${n}`].value = 1;
}

/** Fetches all parts in the background, then says "notepadex-complete". */
async function fetchParts() {
  const waiting = Array.from({ length: count }, (_, n) => n);
  let pause = 2000;
  while (waiting.length) {
    const n = waiting[0];
    try {
      if (!isLoaded(n)) {
        const response = await fetch(partUrl(n));
        if (response.status === 404) {
          // The server has a newer version by now. What is missing here is
          // asked for again when it is needed (`loadPart`).
          console.warn(`NotepadEX: ${response.url} is gone. Reload the page to update.`);
          return;
        }
        if (!response.ok) throw new Error(`${response.status} ${response.url}`);
        const module = await WebAssembly.compile(await response.arrayBuffer());
        // (`loadPart` may have been faster)
        start(n, module);
      }
      waiting.shift();
      pause = 2000;
    } catch (err) {
      console.warn("NotepadEX: a part of the app could not be loaded", err);
      await new Promise((again) => {
        setTimeout(again, pause);
        window.addEventListener("online", again, { once: true });
      });
      pause = Math.min(pause * 2, 60000);
    }
  }
  window.dispatchEvent(new Event("notepadex-complete"));
}

/** The bytes of a part, at once. */
function fetchNow(n) {
  const request = new XMLHttpRequest();
  request.open("GET", partUrl(n), false);
  // bytes as text: a page may not ask for an ArrayBuffer here
  request.overrideMimeType("text/plain; charset=x-user-defined");
  request.send();
  if (request.status !== 200) throw new Error(`${request.status} ${partUrl(n)}`);
  const text = request.responseText;
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < bytes.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

/** Called by the app's code when it needs the part `n` now. */
export function loadPart(n) {
  if (n !== SHARED && !isLoaded(SHARED)) loadPart(SHARED);
  while (!isLoaded(n)) {
    try {
      start(n, compiled[n] ?? new WebAssembly.Module(fetchNow(n)));
    } catch (err) {
      // a worker cannot ask: the page does its work then
      if (!globalThis.window) throw err;
      console.error("NotepadEX: a part of the app could not be loaded", err);
      const again = window.confirm(
        "NotepadEX needs a part of the app that could not be downloaded. Check your connection, then choose OK to try again.\n\n" +
          "If NotepadEX was just updated, choose Cancel and reload the page.",
      );
      if (!again) throw err;
    }
  }
}
