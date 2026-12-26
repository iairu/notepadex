// `process` for the servers written for Node.js.

export const process = {
  env: { PATH: "/none" },
  argv: ["node", "server"],
  platform: "linux",
  version: "",
  versions: {},
  pid: 1,
  browser: true,
  cwd: () => "/",
  exit() {},
  on() {},
  once() {},
  emitWarning() {},
  nextTick: (f, ...a) => queueMicrotask(() => f(...a)),
};
export default process;
export const { env, argv, platform, cwd, nextTick } = process;

// (browsers have none)
globalThis.setImmediate ??= (done, ...given) => setTimeout(done, 0, ...given);
globalThis.clearImmediate ??= (timer) => clearTimeout(timer);
