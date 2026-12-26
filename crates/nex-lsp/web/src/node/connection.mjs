// What the servers written for Node.js speak through: the messages of the
// web worker they run in, instead of a pipe.

import { BrowserMessageReader, BrowserMessageWriter, createConnection, ProposedFeatures } from "vscode-languageserver/browser";
import { Project } from "../project.mjs";
import { mount } from "./files.mjs";

export * from "vscode-languageserver/browser";
export const IPCMessageReader = undefined;
export const IPCMessageWriter = undefined;

/**
 * The connection to the editor, and the files of the opened folder that
 * `wanted(uri)` picks; `changed()` is called after they changed. `project`
 * has them once `opened(params)` resolved, with what `initialize` got.
 */
export function connect(wanted, changed) {
  const connection = createConnection(ProposedFeatures.all, new BrowserMessageReader(self), new BrowserMessageWriter(self));
  const host = {
    documents: new Map(),
    root: undefined,
    request: (method, params) => connection.sendRequest(method, params),
  };
  const project = new Project(host, wanted, () => changed?.());
  mount(project);
  connection.onNotification("nex/changed", () => host.onFilesChanged());
  return {
    connection,
    project,
    async opened({ rootUri }) {
      if (rootUri && rootUri !== "file:///") host.root = rootUri;
      await project.ready();
    },
  };
}

/**
 * For a server that needs something before it can listen: the messages that
 * come until `start()` has made its connection are handed on then.
 */
export async function held(start) {
  const early = [];
  const hold = (event) => early.push(event);
  self.onmessage = hold;
  await start();
  for (const event of early) self.onmessage(event);
}
