// Starts a language server of the web app (web.rs): a web worker running
// `lsp/<script>.js` beside the app, built from crates/nex-lsp/web. The
// messages are JSON-RPC objects here and JSON text on the Rust side.

/**
 * `received(text)` gets each message; `failed(reason)` is called once when
 * the script cannot be loaded or stops with an error before it answers.
 */
export function startWorker(script, received, failed) {
  const base = globalThis.document?.baseURI ?? globalThis.location?.href;
  const url = new URL(`lsp/${script}.js`, base);
  // the build's stamp (index.html), so a new build fetches new servers
  if (globalThis.NOTEPADEX_BUILD) url.searchParams.set("v", globalThis.NOTEPADEX_BUILD);
  const worker = new Worker(url, { name: `lsp-${script}` });
  let answered = false;
  worker.onmessage = (event) => {
    answered = true;
    received(JSON.stringify(event.data));
  };
  worker.onerror = (event) => {
    event.preventDefault();
    console.error(`NotepadEX: language server ${script}:`, event.message ?? "cannot be loaded");
    // an error in one request later on does not end a worker
    if (answered) return;
    worker.onerror = null;
    failed(event.message || "it could not be downloaded");
  };
  return worker;
}

export function postToWorker(worker, text) {
  worker.postMessage(JSON.parse(text));
}

/** Whether the user is in this page: files may have changed when they return. */
export function hasFocus() {
  return globalThis.document?.hasFocus() ?? true;
}

export function stopWorker(worker) {
  worker.onmessage = null;
  worker.onerror = null;
  worker.terminate();
}

// ----- programs of extensions -------------------------------------------------

/** What runs the code of extensions (crates/nex-ext-host/web): loaded when it is first needed. */
export function extensionsPage() {
  const url = new URL("ext/page.js", globalThis.document?.baseURI ?? globalThis.location?.href);
  if (globalThis.NOTEPADEX_BUILD) url.searchParams.set("v", globalThis.NOTEPADEX_BUILD);
  return import(url.href);
}

/**
 * Starts a program of npm in the sandbox of extensions: `spec` (JSON) is for
 * `startProgram` of page.mjs, and so are the callbacks.
 */
export function startProgram(spec, received, printed, failed) {
  let program;
  let early = [];
  let stopped = false;
  extensionsPage().then(
    (page) => {
      if (stopped) return;
      program = page.startProgram(JSON.parse(spec), received, printed, failed);
      for (const text of early) program.post(text);
      early = [];
    },
    (err) => stopped || failed(String(err?.message ?? err)),
  );
  return {
    post: (text) => (program ? program.post(text) : early.push(text)),
    stop: () => {
      stopped = true;
      program?.stop();
    },
  };
}

export function postToProgram(program, text) {
  program.post(text);
}

export function stopProgram(program) {
  program.stop();
}
