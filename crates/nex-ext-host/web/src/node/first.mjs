// The packages in this bundle look for `process` when they load; the one of
// the program comes later (main.mjs). Imported before them.
globalThis.process ??= {
  env: {},
  version: "v22.20.0",
  nextTick: (f, ...args) => queueMicrotask(() => f(...args)),
  emitWarning: () => {},
};
