// `process`, the timers and the other names that are there in every module.

import EventEmitter from "events";
import { Readable, Writable } from "./stream.mjs";
import { Buffer } from "./buffer.mjs";

const VERSION = "22.20.0";
// (a browser wants its own object before them, or nothing: `timer.stop()` would not do)
const [later, never, again, noMore] = ["setTimeout", "clearTimeout", "setInterval", "clearInterval"].map((n) => globalThis[n].bind(globalThis));

// Node's timers are objects.
class Timeout {
  constructor(start, stop) {
    this.start = start;
    this.stop = stop;
    this.id = start();
  }
  ref() {
    return this;
  }
  unref() {
    return this;
  }
  hasRef() {
    return true;
  }
  refresh() {
    this.stop(this.id);
    this.id = this.start();
    return this;
  }
  close() {
    this.stop(this.id);
    return this;
  }
  [Symbol.toPrimitive]() {
    return this.id;
  }
  [Symbol.dispose ?? Symbol.for("dispose")]() {
    this.close();
  }
}

export const timers = {
  setTimeout: (f, ms, ...args) => new Timeout(() => later(f, ms, ...args), never),
  setInterval: (f, ms, ...args) => new Timeout(() => again(f, ms, ...args), noMore),
  setImmediate: (f, ...args) => new Timeout(() => later(f, 0, ...args), never),
  clearTimeout: (t) => (t instanceof Timeout ? t.close() : never(t)),
  clearInterval: (t) => (t instanceof Timeout ? t.close() : noMore(t)),
  clearImmediate: (t) => (t instanceof Timeout ? t.close() : never(t)),
};

/** `out(fd, bytes)` gets what is written; `exit(code)` ends the program. */
export function makeProcess({ argv, env, cwd, out, exit }) {
  const process = new EventEmitter();
  const started = performance.now();
  let folder = cwd;
  const stream = (fd) => {
    const s = new Writable({
      decodeStrings: true,
      write(chunk, _encoding, done) {
        out(fd, chunk);
        done();
      },
    });
    return Object.assign(s, { fd, isTTY: false, _type: "pipe", columns: 80, hasColors: () => false, getColorDepth: () => 1 });
  };
  const hrtime = (before) => {
    const now = performance.now() - started;
    let [s, n] = [Math.floor(now / 1000), Math.floor((now % 1000) * 1e6)];
    if (before) {
      s -= before[0];
      n -= before[1];
      if (n < 0) [s, n] = [s - 1, n + 1e9];
    }
    return [s, n];
  };
  hrtime.bigint = () => BigInt(Math.round((performance.now() - started) * 1e6));
  const memory = () => ({ rss: 1e8, heapTotal: 1e8, heapUsed: 5e7, external: 0, arrayBuffers: 0 });
  Object.assign(process, {
    title: "node", version: `v${VERSION}`,
    versions: { node: VERSION, v8: "12.4.254.21-node.33", uv: "1.51.0", modules: "127", napi: "10" },
    release: { name: "node", lts: "Jod" },
    arch: "x64", platform: "linux", pid: 2, ppid: 1, argv, argv0: "node", execPath: argv[0], execArgv: [], env,
    features: { inspector: false, typescript: false }, config: { variables: {}, target_defaults: {} }, exitCode: undefined,
    stdin: Object.assign(new Readable({ read() {} }), { fd: 0, isTTY: false, setRawMode() {} }),
    stdout: stream(1), stderr: stream(2),
    cwd: () => folder,
    chdir: (path) => void (folder = path),
    exit(code) {
      if (process.exiting) return;
      process.exiting = true;
      process.emit("exit", code ?? process.exitCode ?? 0);
      exit(code ?? process.exitCode ?? 0);
      // nothing after it runs
      throw new Error("the program ended");
    },
    nextTick: (f, ...args) => queueMicrotask(() => f(...args)),
    hrtime, uptime: () => (performance.now() - started) / 1000,
    memoryUsage: Object.assign(memory, { rss: () => 1e8 }),
    resourceUsage: () => ({}), cpuUsage: () => ({ user: 0, system: 0 }), availableMemory: () => 2 ** 31,
    umask: () => 0o22, getuid: () => 1000, geteuid: () => 1000, getgid: () => 1000, getegid: () => 1000, getgroups: () => [1000],
    // (servers look whether the editor that started them is still there)
    kill: () => true,
    emitWarning: (w) => out(2, Buffer.from(`Warning: ${w?.message ?? w}\n`)),
    binding: (name) => {
      if (name === "natives") return {};
      throw new Error(`No such module: ${name}`);
    },
    abort: () => process.exit(134),
    getBuiltinModule: () => undefined,
    setUncaughtExceptionCaptureCallback() {},
    setSourceMapsEnabled() {},
    allowedNodeEnvironmentFlags: new Set(),
    report: {},
  });
  process.reallyExit = process.exit;
  Object.defineProperty(process, Symbol.toStringTag, { value: "process" });
  process.setMaxListeners(0);
  return process;
}
