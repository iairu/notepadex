// Runs one NotepadEX plugin (crates/notepadex/src/nexplugins) in the web app,
// so that a slow one does not hold up the page and one that never comes back
// can be ended from outside. pluginStart in
// crates/notepadex/src/platform/web.js starts it and keeps the time.
//
// The page sends the bytes of the module, then { event } and { reply }. It
// gets [kind, value]: "compiled", "ready", "call" with the bytes of a call,
// "done" after each event, and "failed" with the reason.
//
// A plugin waits for the answers of its calls. WebAssembly's promise
// integration does that: Suspending puts the plugin to sleep, promising
// gives a promise for its end.
"use strict";

const MOST_SENT = 64 * 1024 * 1024;

let exports = null;
let handle = null;
let answered = null;

const send = (kind, value) => postMessage([kind, value], value instanceof Uint8Array ? [value.buffer] : []);

/** Puts bytes into the plugin's memory and gives their address. */
function put(bytes) {
  const at = exports.nex_alloc(bytes.length) >>> 0;
  new Uint8Array(exports.memory.buffer).set(bytes, at);
  return at;
}

async function call(ptr, len) {
  if (!exports) throw new Error("It called NotepadEX before it was started.");
  if (len >>> 0 > MOST_SENT) throw new Error("It sent more than 64 MB at once.");
  const asked = new Uint8Array(exports.memory.buffer, ptr >>> 0, len >>> 0).slice();
  const reply = await new Promise((done) => {
    answered = done;
    send("call", asked);
  });
  const at = put(reply);
  return BigInt.asIntN(64, (BigInt(at) << 32n) | BigInt(reply.length));
}

async function start(wasm) {
  const module = await WebAssembly.compile(wasm);
  for (const i of WebAssembly.Module.imports(module)) {
    if (i.module !== "nex" || i.name !== "call") {
      throw new Error(
        `It imports ${i.module}.${i.name}, which plugins do not have. Build it for wasm32-unknown-unknown, without WASI or wasm-bindgen.`,
      );
    }
  }
  send("compiled");
  const instance = await WebAssembly.instantiate(module, { nex: { call: new WebAssembly.Suspending(call) } });
  for (const name of ["memory", "nex_alloc", "nex_event"]) {
    if (!instance.exports[name]) {
      throw new Error(`It does not export ${name}: it is not built with a plugin SDK for API 1.`);
    }
  }
  exports = instance.exports;
  handle = WebAssembly.promising(exports.nex_event);
  send("ready");
}

const why = (err) => String((err && err.message) || err);

onmessage = ({ data }) => {
  if (data.reply) {
    const done = answered;
    answered = null;
    done?.(data.reply);
  } else if (data.event) {
    (async () => handle(put(data.event), data.event.length))().then(
      () => send("done"),
      (err) => send("failed", `It crashed: ${why(err)}`),
    );
  } else {
    start(data).catch((err) => send("failed", why(err)));
  }
};
