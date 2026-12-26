// Prisma schemas: Prisma's own language server.

import schema from "@prisma/prisma-schema-wasm/src/prisma_schema_build_bg.wasm";
import { ending } from "./project.mjs";
import { connect, held } from "./node/connection.mjs";
import { bring } from "./node/files.mjs";
import { bytes } from "./wasm.mjs";

// its WebAssembly tells here what went wrong, before it stops
let reason = "";
globalThis.PRISMA_WASM_PANIC_REGISTRY = { get: () => reason, set_message: (message) => (reason = message) };

held(async () => {
  // read as soon as the server is loaded
  bring("/server/prisma_schema_build_bg.wasm", await bytes(schema));
  const { startServer } = await import("@prisma/language-server");
  const { connection, opened } = connect((uri) => ending(uri) === "prisma");
  const { onInitialize } = connection;
  connection.onInitialize = (handler) =>
    onInitialize(async (params, ...more) => {
      await opened(params);
      return handler(params, ...more);
    });
  startServer({ connection });
});
