// What the language servers of the web app share: JSON-RPC over a web
// worker's messages (each message one object, no Content-Length framing),
// the open documents, and diagnostics after a pause in the typing.
//
// The editor's side is crates/nex-lsp/src/web.rs.

import { TextDocument } from "vscode-languageserver-textdocument";

/** Milliseconds without a change before a document is checked again. */
const SETTLE = 200;

const METHOD_NOT_FOUND = -32601;
const REQUEST_FAILED = -32803;
const CANCELLED = -32800;

/**
 * Starts a server.
 *
 * `create(host)` returns `{ capabilities, requests, validate, configure }`:
 * the capabilities announced in `initialize`; a function by request method,
 * called with the document (or undefined) and the parameters; the
 * diagnostics of a document; and what to do with new settings.
 *
 * `port` is the worker itself; the tests pass their own.
 */
export function serve(create, port = globalThis) {
  const documents = new Map();
  const timers = new Map();
  const cancelled = new Set();
  const send = (message) => port.postMessage({ jsonrpc: "2.0", ...message });

  const check = async (uri) => {
    timers.delete(uri);
    const document = documents.get(uri);
    if (!document || !server.validate) return;
    const version = document.version;
    let diagnostics;
    try {
      diagnostics = await server.validate(document);
    } catch (err) {
      console.error("NotepadEX language server:", err);
      return;
    }
    // closed or changed meanwhile: a newer check follows
    if (documents.get(uri)?.version !== version) return;
    send({ method: "textDocument/publishDiagnostics", params: { uri, version, diagnostics } });
  };
  const schedule = (uri, delay = SETTLE) => {
    clearTimeout(timers.get(uri));
    timers.set(uri, setTimeout(check, delay, uri));
  };
  const host = {
    documents,
    /** Every open document is checked again (settings or a schema changed). */
    checkAll() {
      for (const uri of documents.keys()) schedule(uri, 0);
    },
  };
  const server = create(host);

  const notifications = {
    "textDocument/didOpen": ({ textDocument: t }) => {
      documents.set(t.uri, TextDocument.create(t.uri, t.languageId, t.version, t.text));
      schedule(t.uri, 0);
    },
    "textDocument/didChange": ({ textDocument: t, contentChanges }) => {
      const document = documents.get(t.uri);
      if (!document) return;
      TextDocument.update(document, contentChanges, t.version);
      schedule(t.uri);
    },
    "textDocument/didClose": ({ textDocument: t }) => {
      clearTimeout(timers.get(t.uri));
      timers.delete(t.uri);
      documents.delete(t.uri);
      send({ method: "textDocument/publishDiagnostics", params: { uri: t.uri, diagnostics: [] } });
    },
    "workspace/didChangeConfiguration": ({ settings }) => {
      server.configure?.(settings ?? {});
      host.checkAll();
    },
    "$/cancelRequest": ({ id }) => cancelled.add(id),
    exit: () => port.close?.(),
  };

  const answer = async (id, method, params) => {
    if (method === "initialize") {
      return {
        capabilities: {
          textDocumentSync: { openClose: true, change: 2, save: false },
          ...server.capabilities,
        },
      };
    }
    if (method === "shutdown") return null;
    const handler = server.requests[method];
    if (!handler) {
      throw Object.assign(new Error(`${method} is not supported`), { code: METHOD_NOT_FOUND });
    }
    // let the changes and cancellations already on their way arrive first
    await new Promise((resolve) => setTimeout(resolve, 0));
    if (cancelled.delete(id)) {
      throw Object.assign(new Error("cancelled"), { code: CANCELLED });
    }
    const uri = params?.textDocument?.uri;
    const document = documents.get(uri);
    if (uri && !document) return null;
    return (await handler(document, params)) ?? null;
  };

  port.onmessage = ({ data }) => {
    const { id, method, params } = data;
    if (!method) return;
    if (id === undefined || id === null) {
      notifications[method]?.(params ?? {});
      return;
    }
    answer(id, method, params ?? {}).then(
      (result) => send({ id, result }),
      (err) => send({
        id,
        error: { code: err?.code ?? REQUEST_FAILED, message: String(err?.message ?? err) },
      }),
    );
  };
}

/** Fetches a JSON schema. The message of a failure is shown in the editor. */
export async function fetchSchema(url) {
  if (!/^https?:/i.test(url)) {
    throw new Error(`the web app cannot read ${url}`);
  }
  let response;
  try {
    response = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
  } catch {
    throw new Error(`${url} cannot be reached`);
  }
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  return response.text();
}

/** How the services load schemas, also those that a schema names by a relative path. */
export const SCHEMAS = {
  schemaRequestService: fetchSchema,
  workspaceContext: {
    resolveRelativePath: (path, base) => new URL(path, base).href,
  },
};

/** The whole document as a range. */
export function wholeRange(document) {
  return { start: { line: 0, character: 0 }, end: document.positionAt(document.getText().length) };
}

/** Links lead to the web: the web app does not have the files next to a document. */
export const LINKS = {
  resolveReference: (ref) => (/^(https?:|mailto:)/i.test(ref) ? ref : undefined),
};

/** For the services that ask what the editor shows: plain text. */
export const CLIENT = {
  textDocument: {
    hover: { contentFormat: ["plaintext"] },
    completion: { completionItem: { documentationFormat: ["plaintext"], snippetSupport: true } },
  },
};
