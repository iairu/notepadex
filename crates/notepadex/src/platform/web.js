// Browser glue of the NotepadEX web app. Called from platform/web.rs.

let input = null;

// Opens the browser's file picker. `deliver(name, bytes)` is called for
// every chosen file, `done()` after the last one.
export function pickFiles(deliver, done) {
  if (!input) {
    input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.style.display = "none";
    document.body.appendChild(input);
  }
  input.onchange = async () => {
    const files = Array.from(input.files || []);
    input.value = "";
    for (const file of files) {
      try {
        deliver(file.name, new Uint8Array(await file.arrayBuffer()));
      } catch (err) {
        console.error("NotepadEX: cannot read", file.name, err);
      }
    }
    done();
  };
  input.click();
}

function isStandaloneIos() {
  return window.navigator.standalone === true;
}

// Hands a file to the user: a download, or the share sheet in an app that
// was added to the iPhone or iPad home screen (downloads do not work there).
export function saveFile(name, bytes) {
  const blob = new Blob([bytes], { type: "application/octet-stream" });
  if (isStandaloneIos() && navigator.canShare) {
    const file = new File([bytes], name, { type: "text/plain" });
    if (navigator.canShare({ files: [file] })) {
      navigator.share({ files: [file] }).catch(() => {});
      return;
    }
  }
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  setTimeout(() => {
    a.remove();
    URL.revokeObjectURL(url);
  }, 1000);
}

// Asks for a file name. Returns null when cancelled.
export function askName(title, suggestion) {
  const answer = window.prompt(title, suggestion);
  return answer === null ? null : answer.trim();
}

export function storageGet(key) {
  try {
    return window.localStorage.getItem(key);
  } catch (err) {
    return null;
  }
}

// Returns false when the browser refused (storage full or switched off).
export function storageSet(key, value) {
  try {
    window.localStorage.setItem(key, value);
    return true;
  } catch (err) {
    return false;
  }
}

export function storageRemove(key) {
  try {
    window.localStorage.removeItem(key);
  } catch (err) {
    // no storage: nothing to remove
  }
}

// Seconds since 1970-01-01 on the user's clock, in local time.
export function localClockSecs() {
  const now = new Date();
  return Math.floor(now.getTime() / 1000) - now.getTimezoneOffset() * 60;
}

export function setTitle(title) {
  if (document.title !== title) document.title = title;
}

// The page around the canvas (an iPhone's status bar area, the browser's
// toolbar) takes the colours of the theme's title bar. The page reads them
// back on the next visit, for its loading screen.
export function setPageColours(background, text) {
  const style = document.documentElement.style;
  style.setProperty("--page", background);
  style.setProperty("--page-text", text);
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = background;
  storageSet("notepadex:page-colours", `${background} ${text}`);
}

// True on phones and tablets: a finger scrolls, and there is no hover.
export function isTouchDevice() {
  return window.matchMedia("(pointer: coarse)").matches;
}

// Asks before the page is closed while `dirty()` says there is unsaved work
// that is not stored. `dirty` begins to store what is left.
export function guardUnload(dirty) {
  window.addEventListener("beforeunload", (event) => {
    if (dirty()) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
  // Store the session when the app goes to the background (the last moment
  // a phone gives us).
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") dirty();
  });
}

// File > Print: the PDF of the printed pages in the browser's print dialog,
// from a hidden frame. Safari (and the iPhone and iPad) print a PDF only
// from a tab of its own, so there it opens in a new tab with its Print
// button. Returns false when the new tab was blocked.
export function printPdf(bytes) {
  const blob = new Blob([bytes], { type: "application/pdf" });
  const url = URL.createObjectURL(blob);
  const ua = navigator.userAgent;
  const safari = /^((?!chrome|chromium|android|crios|fxios).)*safari/i.test(ua) || /iPad|iPhone|iPod/.test(ua);
  const later = () => setTimeout(() => URL.revokeObjectURL(url), 10 * 60 * 1000);
  if (safari) {
    later();
    return window.open(url, "_blank") !== null;
  }
  const frame = document.createElement("iframe");
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0;visibility:hidden";
  frame.src = url;
  frame.addEventListener("load", () => {
    try {
      frame.contentWindow.focus();
      frame.contentWindow.print();
    } catch (e) {
      window.open(url, "_blank");
    }
    setTimeout(() => {
      frame.remove();
      URL.revokeObjectURL(url);
    }, 10 * 60 * 1000);
  });
  document.body.appendChild(frame);
  return true;
}

// The browser's language, such as "en-US": the paper of its region.
export function browserLanguage() {
  return navigator.language || "";
}

// Opens a URL in a new browser tab. Returns false when it was blocked.
export function openUrl(url) {
  const w = window.open(url, "_blank", "noopener");
  return w !== null || true;
}

// Reads the HTML (or RTF) flavour of the clipboard. Calls `deliver(text)`
// with the content, or with null when there is none or access is refused.
export function readClipboardType(mime, deliver) {
  if (!navigator.clipboard || !navigator.clipboard.read) {
    deliver(null);
    return;
  }
  navigator.clipboard
    .read()
    .then(async (items) => {
      for (const item of items) {
        if (item.types.includes(mime)) {
          const blob = await item.getType(mime);
          deliver(await blob.text());
          return;
        }
      }
      deliver(null);
    })
    .catch(() => deliver(null));
}

// Puts HTML and its text on the clipboard (NppExport's Copy HTML). False
// when the browser has no ClipboardItem.
export function writeClipboardHtml(text, html) {
  if (!navigator.clipboard || !navigator.clipboard.write || typeof ClipboardItem === "undefined") {
    return false;
  }
  const item = new ClipboardItem({
    "text/plain": new Blob([text], { type: "text/plain" }),
    "text/html": new Blob([html], { type: "text/html" }),
  });
  navigator.clipboard.write([item]).catch(() => navigator.clipboard.writeText(text).catch(() => {}));
  return true;
}

// Fetches a font of the web app (fonts/). Calls `deliver(bytes)` with its
// bytes, or with null when it cannot be fetched (offline on a first visit).
export function fetchFont(url, deliver) {
  fetch(url)
    .then((r) => (r.ok ? r.arrayBuffer() : null))
    .then((b) => deliver(b ? new Uint8Array(b) : null))
    .catch(() => deliver(null));
}

// Downloads two files; `deliver(first, second)` gets their bytes, or two
// nulls when either failed (Plugins > DSpellCheck: a dictionary).
export function fetchPair(first, second, deliver) {
  const get = (url) =>
    fetch(url).then((r) => {
      if (!r.ok) throw new Error(`${r.status} ${url}`);
      return r.arrayBuffer();
    });
  Promise.all([get(first), get(second)])
    .then(([a, b]) => deliver(new Uint8Array(a), new Uint8Array(b)))
    .catch((err) => {
      console.error("NotepadEX: download failed", err);
      deliver(null, null);
    });
}

// The HTTP client (crate::http_net): sends a request with fetch.
// `deliver(status, reason, headers, url, bytes)` gets the response, or
// status 0 and the error in place of the reason. The page sees only what
// the server allows it to (CORS).
export function httpSend(method, url, headers, body, follow, timeoutMs, deliver) {
  const call = new AbortController();
  const timer = setTimeout(() => call.abort("timeout"), timeoutMs);
  const fail = (err) => {
    const why = call.signal.aborted ? "timeout" : String((err && err.message) || err);
    deliver(0, why, "[]", url, null);
  };
  try {
    fetch(url, {
      method,
      headers: JSON.parse(headers),
      body: body && body.length ? body : undefined,
      redirect: follow ? "follow" : "manual",
      cache: "no-store",
      signal: call.signal,
    })
      .then(async (r) => {
        if (r.type === "opaqueredirect") throw new Error("redirect");
        const bytes = new Uint8Array(await r.arrayBuffer());
        deliver(r.status, r.statusText, JSON.stringify([...r.headers]), r.url, bytes);
      })
      .catch(fail)
      .finally(() => clearTimeout(timer));
  } catch (err) {
    clearTimeout(timer);
    fail(err);
  }
  return call;
}

export function httpCancel(call) {
  call.abort("cancelled");
}

// The HTTP client's WebSockets. `deliver(kind, code, text, bytes)`: open
// (0, with the protocol), a text (1), bytes (2), closed (3, with the
// reason). A page cannot set the headers of the handshake.
export function socketOpen(url, protocols, deliver) {
  const list = protocols.split(",").map((p) => p.trim()).filter(Boolean);
  let socket;
  try {
    socket = new WebSocket(url, list);
  } catch (err) {
    setTimeout(() => deliver(3, 0, String((err && err.message) || err), null));
    return null;
  }
  socket.binaryType = "arraybuffer";
  socket.onopen = () => deliver(0, 0, socket.protocol, null);
  socket.onmessage = (e) => {
    if (typeof e.data === "string") deliver(1, 0, e.data, null);
    else deliver(2, 0, "", new Uint8Array(e.data));
  };
  socket.onclose = (e) => deliver(3, e.code, e.reason, null);
  return socket;
}

export function socketSay(socket, data) {
  if (socket && socket.readyState === WebSocket.OPEN) socket.send(data);
}

export function socketClose(socket) {
  if (socket) socket.close(1000);
}

// Tasks (crate::tasks): JavaScript run in a worker of its own, so that a
// long loop does not stop the editor and Stop Task can end it. The
// worker's console lines go to `deliver(0, line)`; the end of the code
// (and of the promise it returns) to `deliver(1, "")`, an error to
// `deliver(2, message)`. Callbacks the code leaves (timers) still print
// until the next task or Stop Task. The worker is website/static/app/task-worker.js.
export function runScript(code, name, echo, deliver) {
  const worker = new Worker(new URL(`task-worker.js?v=${globalThis.NOTEPADEX_BUILD ?? ""}`, document.baseURI));
  worker.onmessage = (e) => deliver(e.data[0], String(e.data[1]));
  worker.onerror = (e) => {
    e.preventDefault();
    deliver(2, e.message || "The task's code could not run");
  };
  worker.postMessage([code, name, echo]);
  return worker;
}

export function stopScript(worker) {
  worker.terminate();
}

// A short alert tone (Preferences > MISC. > "Mute all sounds" unchecked),
// as the system's beep on the desktop. One audio context for the page.
let beepContext = null;
export function beep() {
  try {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    if (!Ctx) return;
    beepContext = beepContext || new Ctx();
    const ctx = beepContext;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.value = 880;
    gain.gain.setValueAtTime(0.15, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.15);
    osc.connect(gain).connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.15);
  } catch (_) {
    // no sound in this browser
  }
}

// Tones one after the other: hertz (0 is silence) and milliseconds in turn.
let toneGain = null;
export function tones(list) {
  try {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    if (!Ctx) return;
    beepContext = beepContext || new Ctx();
    const ctx = beepContext;
    // those still heard end
    toneGain?.disconnect();
    toneGain = ctx.createGain();
    toneGain.connect(ctx.destination);
    let at = ctx.currentTime + 0.01;
    for (let i = 0; i + 1 < list.length; i += 2) {
      const end = at + list[i + 1] / 1000;
      if (list[i] > 0) {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.frequency.value = list[i];
        gain.gain.setValueAtTime(0, at);
        gain.gain.linearRampToValueAtTime(0.25, at + 0.008);
        gain.gain.setValueAtTime(0.25, Math.max(at + 0.008, end - 0.008));
        gain.gain.linearRampToValueAtTime(0, end);
        osc.connect(gain).connect(toneGain);
        osc.start(at);
        osc.stop(end);
      }
      at = end;
    }
  } catch (_) {
    // no sound in this browser
  }
}

// ----- NotepadEX plugins (crate::nexplugins) ---------------------------------
//
// A plugin is a WebAssembly module of its own, with its own memory. Its one
// import is nex.call: it cannot reach the page, the network or the storage
// except by asking NotepadEX. The interface is that of the nex-plugin-api
// crate.

const PLUGIN_MEMORY = 256 * 1024 * 1024;
/** Milliseconds a plugin may compute over one event. */
const PLUGIN_TIME = 10_000;
const PLUGIN_TICK = 500;

// Whether plugins can run in workers: they wait there for the answers of
// their calls, which browsers before Chrome 137, Firefox 153 and Safari 27
// cannot do. There they run in the page (pluginInPage).
export function pluginsInWorkers() {
  return typeof WebAssembly.Suspending === "function" && typeof WebAssembly.promising === "function";
}

// Starts a plugin in a worker (website/static/app/plugin-worker.js), which
// says what it does with `deliver(kind, text, bytes)`: "ready", "call",
// "done" and at last, if it comes to that, "failed".
export function pluginStart(wasm, deliver) {
  const worker = new Worker(new URL(`plugin-worker.js?v=${globalThis.NOTEPADEX_BUILD ?? ""}`, document.baseURI), {
    name: "plugin",
  });
  const plugin = { worker, clock: 0, left: PLUGIN_TIME, since: 0 };
  const failed = (why) => {
    pluginStop(plugin);
    deliver("failed", why, undefined);
  };
  plugin.late = () => failed(`It did not come back within ${PLUGIN_TIME / 1000} seconds and was stopped.`);
  worker.onmessage = ({ data: [kind, value] }) => {
    pluginPause(plugin);
    if (kind === "failed") failed(value);
    // the compiler's time is not the plugin's
    else if (kind === "compiled") pluginRun(plugin);
    // many calls, with a little time between them each
    else if (kind === "call" && plugin.left <= 0) plugin.late();
    else deliver(kind, undefined, value);
  };
  worker.onerror = (e) => {
    e.preventDefault();
    failed(e.message || "What runs plugins could not be loaded. Check the connection and reload the page.");
  };
  worker.postMessage(wasm, [wasm.buffer]);
  return plugin;
}

// The clock runs while the plugin computes, and stands while it waits for an
// answer. No more than a tick counts at once: when the page itself was held
// up, or the computer slept, that is not the plugin's fault, and what the
// plugin sent meanwhile is read before the next tick.
function pluginCount(plugin) {
  const now = performance.now();
  plugin.left -= Math.min(now - plugin.since, PLUGIN_TICK);
  plugin.since = now;
}

function pluginRun(plugin) {
  plugin.since = performance.now();
  plugin.clock = setInterval(() => {
    pluginCount(plugin);
    if (plugin.left <= 0) plugin.late();
  }, PLUGIN_TICK);
}

function pluginPause(plugin) {
  if (!plugin.clock) return;
  clearInterval(plugin.clock);
  plugin.clock = 0;
  pluginCount(plugin);
}

export function pluginSend(plugin, event) {
  plugin.left = PLUGIN_TIME;
  pluginRun(plugin);
  plugin.worker.postMessage({ event }, [event.buffer]);
}

export function pluginAnswer(plugin, reply) {
  pluginRun(plugin);
  plugin.worker.postMessage({ reply }, [reply.buffer]);
}

export function pluginStop(plugin) {
  pluginPause(plugin);
  // what it sent before it ended may still be on its way
  plugin.worker.onmessage = null;
  plugin.worker.onerror = null;
  plugin.worker.terminate();
}

// Compiles and starts a plugin in the page, for browsers that cannot do it in
// a worker: `done(instance)`, or `done(null, error)`.
// `call` takes the bytes of a call and returns those of the answer.
export function pluginInPage(wasm, call, done) {
  const start = async () => {
    const module = await WebAssembly.compile(wasm);
    for (const i of WebAssembly.Module.imports(module)) {
      if (i.module !== "nex" || i.name !== "call") {
        throw new Error(
          `It imports ${i.module}.${i.name}, which plugins do not have. Build it for wasm32-unknown-unknown, without WASI or wasm-bindgen.`,
        );
      }
    }
    let exports = null;
    const instance = await WebAssembly.instantiate(module, {
      nex: {
        call(ptr, len) {
          if (!exports) throw new Error("It called NotepadEX before it was started.");
          const asked = new Uint8Array(exports.memory.buffer, ptr >>> 0, len >>> 0).slice();
          const reply = call(asked);
          const at = exports.nex_alloc(reply.length) >>> 0;
          new Uint8Array(exports.memory.buffer).set(reply, at);
          return BigInt.asIntN(64, (BigInt(at) << 32n) | BigInt(reply.length));
        },
      },
    });
    for (const name of ["memory", "nex_alloc", "nex_event"]) {
      if (!instance.exports[name]) {
        throw new Error(`It does not export ${name}: it is not built with a plugin SDK for API 1.`);
      }
    }
    exports = instance.exports;
    return instance;
  };
  start().then(
    (instance) => done(instance, undefined),
    (err) => done(null, String((err && err.message) || err)),
  );
}

// Hands a plugin in the page an event; returns what went wrong, if anything.
export function pluginEvent(instance, json) {
  try {
    const { memory, nex_alloc, nex_event } = instance.exports;
    const at = nex_alloc(json.length) >>> 0;
    new Uint8Array(memory.buffer).set(json, at);
    nex_event(at, json.length);
    if (memory.buffer.byteLength > PLUGIN_MEMORY) return "It used more than 256 MB of memory.";
    return undefined;
  } catch (err) {
    return `It crashed: ${(err && err.message) || err}`;
  }
}

// Asks for one .wasm file: `deliver(name, bytes)`.
export function pickPlugin(deliver) {
  const field = document.createElement("input");
  field.type = "file";
  field.accept = ".wasm,application/wasm";
  field.onchange = async () => {
    const file = (field.files || [])[0];
    if (file) deliver(file.name, new Uint8Array(await file.arrayBuffer()));
  };
  field.click();
}
