// Runs the tests, on the code bundled as the web app's is.

import { build } from "esbuild";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { buildAll, options } from "../build.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
// (beside the packages, which the tests load too)
const out = mkdtempSync(join(here, "../node_modules/.test-"));
let failed = 0;
try {
  await build({ ...options, minify: false, format: "esm", entryPoints: ["src/node/main.mjs"], outfile: join(out, "main.mjs") });
  await buildAll(join(out, "ext"));
  const env = { ...process.env, BUILT: out };
  for (const args of [["--test", "host.test.mjs"], ["program.mjs"]]) {
    // both, also when the first one fails
    failed = (spawnSync(process.execPath, args, { cwd: here, env, stdio: "inherit" }).status ?? 1) || failed;
  }
} finally {
  rmSync(out, { recursive: true, force: true });
}
process.exit(failed);
