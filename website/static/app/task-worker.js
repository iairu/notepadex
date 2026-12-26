// Runs the JavaScript of a task or of a .http file in the NotepadEX web app
// (runScript in crates/notepadex/src/platform/web.js). It is a file of its
// own because the page forbids eval, in the workers it makes from a text
// too: a worker loaded from the site has rules of its own.
const send = (kind, text) => postMessage([kind, text]);
const show = (v) => {
  if (typeof v === "string") return v;
  if (v instanceof Error) return v.stack || String(v);
  try {
    const s = JSON.stringify(v, null, 2);
    return s === undefined ? String(v) : s;
  } catch {
    return String(v);
  }
};
for (const level of ["log", "info", "warn", "error", "debug", "trace"]) {
  console[level] = (...args) => send(0, args.map(show).join(" "));
}
self.onerror = (message, source, line, column, error) => {
  send(2, error && error.stack ? error.stack : String(message));
  return true;
};
self.onunhandledrejection = (e) => send(2, show(e.reason));
onmessage = async (e) => {
  const [code, name, echo] = e.data;
  try {
    let value = (0, eval)(code + "\n//# sourceURL=" + name);
    if (value instanceof Promise) value = await value;
    if (echo && value !== undefined) send(0, show(value));
    send(1, "");
  } catch (err) {
    send(2, err && err.stack ? String(err.stack) : show(err));
  }
};
