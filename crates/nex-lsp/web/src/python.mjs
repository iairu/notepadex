// Python: basedpyright, whose build for browsers is a web worker of its own
// that starts more of them. This one stands between it and the editor, and
// gives it the files of the opened folder.

import pyright from "nex:pyright";
import { pathOf, Project } from "./project.mjs";
import { address } from "./wasm.mjs";

const start = (message, transfer = []) => {
  const worker = new Worker(address(pyright));
  worker.onerror = (event) => {
    event.preventDefault?.();
    console.error("NotepadEX language server python:", event.message);
  };
  worker.postMessage(message, transfer);
  return worker;
};

const server = start({ type: "browser/boot", mode: "foreground" });

const asked = new Map();
let lastAsked = 0;
const host = {
  documents: new Map(),
  root: undefined,
  request(method, params) {
    return new Promise((resolve, reject) => {
      const id = `nex-${++lastAsked}`;
      asked.set(id, { resolve, reject });
      self.postMessage({ jsonrpc: "2.0", id, method, params });
    });
  },
};
const BROUGHT = "file:///typeshed-fallback/";
const READ = /(\.pyi?|\/pyrightconfig\.json|\/pyproject\.toml|\/py\.typed)$/i;
const project = new Project(host, (uri) => READ.test(uri), update);

/** URI -> the text that the server has. */
const given = new Map();
function texts() {
  const all = [];
  for (const [uri, { document }] of project.files) if (document) all.push([uri, document.getText()]);
  return all;
}
/** The files have changed, come or gone. */
function update() {
  if (waiting) return;
  const now = new Map(texts());
  const tell = (method, params) => server.postMessage({ jsonrpc: "2.0", method, params });
  for (const [uri, text] of now) {
    if (given.get(uri) !== text) tell("pyright/createFile", { uri, kind: "create", text });
    given.set(uri, text);
  }
  for (const uri of [...given.keys()]) {
    if (now.has(uri)) continue;
    given.delete(uri);
    tell("pyright/deleteFile", { uri, kind: "delete" });
  }
  // it looks at the imports of a document again when that changes: here, by nothing
  const start = { line: 0, character: 0 };
  for (const [uri, version] of open) {
    tell("textDocument/didChange", { textDocument: { uri, version }, contentChanges: [{ range: { start, end: start }, text: "" }] });
  }
}

/** The open documents, and the version of each. */
const open = new Map();
function follow({ method, params }) {
  if (method === "textDocument/didOpen" || method === "textDocument/didChange") open.set(params.textDocument.uri, params.textDocument.version);
  else if (method === "textDocument/didClose") open.delete(params.textDocument.uri);
}

// what comes before the files are read
let waiting = [];
async function initialize(message) {
  const { params } = message;
  if (params.rootUri && params.rootUri !== "file:///") host.root = params.rootUri;
  await project.ready();
  for (const [uri, text] of texts()) given.set(uri, text);
  const files = Object.fromEntries([...given].map(([uri, text]) => [pathOf(uri), text]));
  const initializationOptions = { ...params.initializationOptions, files };
  server.postMessage({ ...message, params: { ...params, initializationOptions } });
  const messages = waiting;
  waiting = undefined;
  for (const early of messages) server.postMessage(early);
  // read later than the server could wait
  update();
}

self.onmessage = ({ data }) => {
  const question = data.method ? undefined : asked.get(data.id);
  if (question) {
    asked.delete(data.id);
    if (data.error) question.reject(new Error(data.error.message));
    else question.resolve(data.result);
  } else if (data.method === "initialize") void initialize(data);
  else if (data.method === "nex/changed") host.onFilesChanged();
  else {
    follow(data);
    if (waiting) waiting.push(data);
    else server.postMessage(data);
  }
};
server.onmessage = ({ data }) => {
  if (data?.type === "browser/newWorker") {
    const { initialData, port } = data;
    start({ type: "browser/boot", mode: "background", initialData, port }, [port]);
    return;
  }
  // the types that it brings along are no files that the editor could open
  if (Array.isArray(data.result)) data.result = data.result.filter((r) => !String(r?.uri ?? r?.targetUri).startsWith(BROUGHT));
  self.postMessage(data);
};
