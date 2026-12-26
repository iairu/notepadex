// The editor's side of a server that runs as the web app's do: its bundled
// script in a worker.

import { pathToFileURL } from "node:url";
import { Worker } from "node:worker_threads";

/** Where the tests ask, in the text of a document. */
const MARK = "¦";
const ROOT = "file:///w";

/**
 * Starts the server `script` and opens `file` of `files`, by path in the
 * folder /w. Texts are marked with ¦ where questions are asked.
 */
export async function start(script, { file, language, files, settings = {}, options = null, folder = true }) {
  files = { ...files };
  // the documents of no folder are at the top (crates/nex-lsp/src/web.rs)
  const root = folder ? ROOT : "file://";
  const uri = (path) => `${root}/${encodeURI(path)}`;
  const path = (u) => decodeURIComponent(u.slice(root.length + 1));
  const marked = files[file];
  const offset = Math.max(marked.indexOf(MARK), 0);
  const before = marked.slice(0, offset).split("\n");
  const position = { line: before.length - 1, character: before.at(-1).length };
  files[file] = marked.replace(MARK, "");

  const worker = new Worker(new URL("browser.cjs", import.meta.url), {
    workerData: { script: pathToFileURL(`${process.env.NEX_LSP_OUT}/${script}.js`).href },
  });
  const waiting = new Map(), warnings = [], published = new Map(), listeners = new Set();
  let failed;
  const died = new Promise((_, reject) => (failed = reject));
  died.catch(() => {});
  worker.on("error", failed);
  const send = (message) => worker.postMessage({ jsonrpc: "2.0", ...message });
  const answers = {
    "nex/files": () => ({ files: Object.keys(files).map((f) => ({ uri: uri(f), stamp: null })) }),
    "nex/read": ({ uris }) => ({ files: uris.map((u) => (path(u) in files ? { text: files[path(u)], stamp: files[path(u)] } : null)) }),
    "nex/list": ({ uris }) => ({
      folders: uris.map((u) => {
        const start = path(u) ? `${path(u)}/` : "";
        const names = Object.keys(files).filter((f) => f.startsWith(start)).map((f) => f.slice(start.length));
        return names.length ? Object.fromEntries(names.map((n) => [n.split("/")[0], n.includes("/")])) : null;
      }),
    }),
    "workspace/configuration": ({ items }) => items.map(({ section }) => settings[section] ?? null),
  };
  worker.on("message", (m) => {
    if (m.method === "test/warning") warnings.push(m.params);
    else if (m.method && m.id !== undefined) send({ id: m.id, result: answers[m.method]?.(m.params) ?? null });
    else if (m.method === "textDocument/publishDiagnostics") {
      published.set(m.params.uri, m.params.diagnostics);
      for (const listener of listeners) listener();
    } else if (!m.method) waiting.get(m.id)?.(m);
  });
  let id = 0;
  const request = (method, params) => Promise.race([died, new Promise((resolve, reject) => {
    waiting.set(++id, (m) => (m.error ? reject(new Error(m.error.message)) : resolve(m.result)));
    send({ id, method, params });
  })]);
  const { capabilities } = await request("initialize", {
    processId: null, rootUri: folder ? ROOT : null, workspaceFolders: folder ? [{ uri: ROOT, name: "w" }] : null, initializationOptions: options,
    capabilities: {
      workspace: { configuration: true, workspaceFolders: true },
      textDocument: { hover: { contentFormat: ["plaintext"] }, completion: { completionItem: { snippetSupport: true } } },
    },
  });
  send({ method: "initialized", params: {} });
  send({ method: "workspace/didChangeConfiguration", params: { settings } });
  send({ method: "textDocument/didOpen", params: { textDocument: { uri: uri(file), languageId: language, version: 1, text: files[file] } } });
  return {
    capabilities, files, warnings, request, send, uri: uri(file), text: files[file],
    ask: (method, more) => request(`textDocument/${method}`, { textDocument: { uri: uri(file) }, position, ...more }),
    /** The mistakes shown, once `enough` says that they are all there. */
    mistakes: (enough = () => true) => Promise.race([died, new Promise((resolve) => {
      const look = () => {
        const list = published.get(uri(file));
        if (!list || !enough(list)) return;
        listeners.delete(look);
        resolve(list);
      };
      listeners.add(look);
      look();
    })]),
    stop: () => worker.terminate(),
  };
}

/** "file:line" of each place, sorted. */
export const places = (list) => [list ?? []].flat()
  .map((l) => `${decodeURIComponent((l.uri ?? l.targetUri).slice(ROOT.length + 1))}:${(l.range ?? l.targetSelectionRange).start.line + 1}`).sort();
export const labels = (list) => (list?.items ?? list ?? []).map((i) => i.label);
/** The names of an outline, those inside of others in brackets. */
export const outline = (list) => (list ?? []).map((s) => s.name + (s.children?.length ? `(${outline(s.children)})` : "")).join(" ");
export const said = (hover) => {
  const text = (c) => (typeof c === "string" ? c : (c?.value ?? ""));
  return [hover?.contents ?? []].flat().map(text).join("\n");
};
