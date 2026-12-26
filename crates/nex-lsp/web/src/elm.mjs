// Elm: elm-language-server, which has an entry for browsers. The compiler,
// elm-format and elm-review are programs, which only the desktop program can
// run; types and imports are the server's own work.

import "./node/tree-sitter.mjs";
import {
  readFileWithCachedVirtualPackageFile, startCommonServer, virtualPackagesRoot,
} from "../node_modules/@elm-tooling/elm-language-server/out/common/index.js";
import grammar from "../node_modules/@elm-tooling/elm-language-server/out/tree-sitter-elm.wasm";
import { URI } from "vscode-uri";
import { ending, uriOf } from "./project.mjs";
import { connect } from "./node/connection.mjs";
import { bring, existsSync, list, readFileSync } from "./node/files.mjs";
import { address } from "./wasm.mjs";

/** For files that belong to no project: what `elm init` writes. */
const newProject = (folder) => JSON.stringify({
  type: "application",
  "source-directories": [folder],
  "elm-version": "0.19.1",
  dependencies: {
    direct: { "elm/browser": "1.0.2", "elm/core": "1.0.5", "elm/html": "1.0.0" },
    indirect: { "elm/json": "1.1.3", "elm/time": "1.0.0", "elm/url": "1.0.0", "elm/virtual-dom": "1.0.3" },
  },
  "test-dependencies": { direct: {}, indirect: {} },
});

/** A package that could not be downloaded, so that the rest works without it. */
const EMPTY_PACKAGE = JSON.stringify({ type: "package", "exposed-modules": [], dependencies: {}, "test-dependencies": {} });

const { connection, opened } = connect((uri) => ending(uri) === "elm" || uri.endsWith("/elm.json"));
const packages = new Map();
const text = (path) => readFileSync(path, "utf8");
let complete = true;
/** The files of packages, which are on GitHub: Elm publishes no package from elsewhere. */
async function download(url) {
  try {
    const response = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
    if (response.ok) return await response.text();
    // the server asks for files that the package may not have
    if (response.status === 404 && !url.endsWith("/elm.json")) return "";
  } catch {
    // no network
  }
  complete = false;
  return url.endsWith("/elm.json") ? EMPTY_PACKAGE : "";
}
const files = {
  readFile: (uri) =>
    readFileWithCachedVirtualPackageFile(
      uri,
      async (wanted) => {
        if (wanted.scheme === "file") return text(wanted.path);
        return download(wanted.toString());
      },
      {
        getVirtualPackageRoot: () => virtualPackagesRoot,
        get: async (key) => packages.get(key.toString()),
        set: async (key, value) => void packages.set(key.toString(), value),
      },
    ),
  readFileSync: (uri) => (existsSync(uri.path) ? text(uri.path) : ""),
  readDirectory: async (uri) => {
    const folder = `${uriOf(uri.path).replace(/\/$/, "")}/`;
    return list().filter((f) => f.startsWith(folder) && f.endsWith(".elm")).map((f) => URI.parse(f));
  },
  fileExists: (uri) => existsSync(uri.path),
  watchFile: () => ({ dispose() {} }),
  getElmPackagesRoot: () => virtualPackagesRoot,
};

const { onInitialize } = connection;
connection.onInitialize = (handler) =>
  onInitialize(async (params, ...more) => {
    await opened(params);
    const projects = list().filter((uri) => uri.endsWith("/elm.json"));
    if (!projects.length) {
      const root = (params.rootUri ?? "file:///").replace(/\/$/, "");
      bring(URI.parse(`${root}/elm.json`).path, newProject(list().some((uri) => uri.startsWith(`${root}/src/`)) ? "src" : "."));
      projects.push(`${root}/elm.json`);
    }
    const initializationOptions = {
      ...params.initializationOptions,
      treeSitterElmWasmUri: address(grammar),
      elmJsonFiles: projects,
      disableElmLSDiagnostics: false,
      elmReviewDiagnostics: "off",
      onlyUpdateDiagnosticsOnSave: false,
    };
    const result = await handler({ ...params, initializationOptions }, ...more);
    // elm-format is a program
    delete result.capabilities.documentFormattingProvider;
    return result;
  });
// Without its packages, everything that uses one would be reported.
const { sendDiagnostics } = connection;
connection.sendDiagnostics = (params) =>
  sendDiagnostics.call(connection, complete ? params : { ...params, diagnostics: [] });

startCommonServer(connection, files, "");

// The server takes no documents before it has read the project, which it does
// after `initialized`: what comes earlier is handed on then.
const deliver = self.onmessage;
let waiting = [];
self.onmessage = (event) => {
  if (waiting && /^(textDocument|workspace\/symbol)/.test(event.data.method)) waiting.push(event);
  else deliver.call(self, event);
};
const { createWorkDoneProgress } = connection.window;
connection.window.createWorkDoneProgress = async () => {
  const progress = await createWorkDoneProgress.call(connection.window);
  const { done } = progress;
  progress.done = () => {
    done.call(progress);
    const events = waiting ?? [];
    waiting = undefined;
    for (const event of events) deliver.call(self, event);
  };
  return progress;
};
