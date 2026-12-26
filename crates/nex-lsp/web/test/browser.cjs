// Makes a thread of Node.js look like a web worker of the browser, and runs
// the script at `workerData.script` in it.

const { parentPort, workerData, Worker: Thread, MessagePort } = require("node:worker_threads");
const { readFileSync } = require("node:fs");
const { fileURLToPath } = require("node:url");

globalThis.self = globalThis;
globalThis.WorkerGlobalScope = Object;
globalThis.location = { href: workerData.script };
globalThis.postMessage = (message, transfer) => parentPort.postMessage(message, transfer);
globalThis.close = () => parentPort.close();
console.warn = (...said) => parentPort.postMessage({ method: "test/warning", params: said.join(" ") });
const listeners = new Set();
globalThis.addEventListener = (kind, listener) => kind === "message" && listeners.add(listener);
globalThis.removeEventListener = (_, listener) => listeners.delete(listener);
globalThis.onmessage = null;
parentPort.on("message", (data) => {
  globalThis.onmessage?.({ data });
  for (const listener of [...listeners]) listener({ data });
});
// (its own `Response` needs the `Buffer` that is taken away below)
const net = globalThis.fetch;
globalThis.fetch = async (url) => {
  if (workerData.network && String(url).startsWith("https:")) return net(url);
  if (!String(url).startsWith("file:")) throw new TypeError("no network in the tests");
  const file = readFileSync(fileURLToPath(url));
  const arrayBuffer = async () => file.buffer.slice(file.byteOffset, file.byteOffset + file.length);
  const response = { ok: true, status: 200, headers: new Map(), arrayBuffer, text: async () => file.toString() };
  return Object.assign(response, { clone: () => response });
};
delete WebAssembly.compileStreaming;
delete WebAssembly.instantiateStreaming;
globalThis.Worker = class {
  constructor(script) {
    this.thread = new Thread(__filename, { workerData: { script: String(script) } });
    this.thread.on("message", (data) => this.onmessage?.({ data }));
    this.thread.on("error", (error) => (workerData.debug && console.error(error), this.onerror?.(error)));
  }
  postMessage(message, transfer) {
    this.thread.postMessage(message, transfer);
  }
  terminate() {
    this.thread.terminate();
  }
};
const code = readFileSync(fileURLToPath(workerData.script), "utf8");
// loaded when first used, and then with the `Buffer`
void [globalThis.Response, globalThis.WebSocket];
globalThis.fetch.call;
net("data:,").catch(() => {});
// what some servers ask to tell a browser from Node.js
delete globalThis.process;
delete globalThis.global;
delete globalThis.setImmediate;
delete globalThis.clearImmediate;
if (!workerData.network) delete globalThis.Buffer;
(0, eval)(code);
