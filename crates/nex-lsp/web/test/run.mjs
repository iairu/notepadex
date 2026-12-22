// Runs the tests on the servers bundled as the web app's are: the packages
// load differently in Node.js.

import { build } from "esbuild";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { bundle, RESOLVE } from "../build.mjs";

const out = mkdtempSync(join(tmpdir(), "nex-web-lsp-"));
const file = join(out, "servers.test.mjs");
await build({
  ...RESOLVE,
  entryPoints: [fileURLToPath(new URL("servers.test.mjs", import.meta.url))],
  outfile: file,
  format: "esm",
  platform: "browser",
  external: ["node:*"],
});
await bundle(out);
const { status } = spawnSync(process.execPath, ["--test", file], { stdio: "inherit" });
rmSync(out, { recursive: true, force: true });
process.exit(status ?? 1);
