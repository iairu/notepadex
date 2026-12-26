// Shell scripts: bash-language-server. ShellCheck and shfmt are programs,
// which only the desktop program can run.

import "./node/tree-sitter.mjs";
import server from "bash-language-server/out/server.js";
import grammar from "bash-language-server/tree-sitter-bash.wasm";
import { wanted } from "./bash-names.mjs";
import { connect } from "./node/connection.mjs";
import { bring } from "./node/files.mjs";
import { bytes } from "./wasm.mjs";

let running;
const { connection, opened } = connect(wanted, () => running?.startBackgroundAnalysis());

connection.onInitialize(async (params) => {
  const [parser] = await Promise.all([bytes(grammar), opened(params)]);
  bring("/tree-sitter-bash.wasm", parser);
  running = await server.default.initialize(connection, {
    ...params,
    capabilities: { ...params.capabilities, workspace: {} },
    initializationOptions: { shellcheckPath: "", shfmt: { path: "" } },
  });
  running.register(connection);
  return { capabilities: { ...running.capabilities(), documentFormattingProvider: false } };
});
connection.listen();
