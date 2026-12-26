// The sandbox that runs the code of extensions (docs: page.mjs). This page
// is shown in a hidden frame that belongs to no site: it has no storage, no
// cookies and, by its policy, no network. It starts web workers, which have
// as little, and gives each the port over which it speaks with the app.
(() => {
  const app = window.parent;
  // opened by itself, or in a frame that is not a sandbox: do nothing
  if (app === window || self.origin !== "null") return;
  const workers = new Map();
  const texts = new Map();
  addEventListener("message", (event) => {
    if (event.source !== app) return;
    const { start, code, stop, id } = event.data;
    if (stop) {
      workers.get(id)?.terminate();
      workers.delete(id);
      return;
    }
    if (code) texts.set(start, URL.createObjectURL(new Blob([code], { type: "text/javascript" })));
    const [port] = event.ports;
    const worker = new Worker(texts.get(start));
    workers.set(id, worker);
    worker.onerror = (e) => {
      e.preventDefault();
      app.postMessage({ failed: id, why: e.message || "it does not start" }, "*");
    };
    worker.postMessage(null, [port]);
  });
  app.postMessage({ ready: true }, "*");
})();
