// Writes the translated pages of the Help Book for the web app, which fetches the
// language it is shown in (crates/notepadex/src/help). Called by build-app.sh:
//   node tools/help-pages.mjs dist/app/help
//
// One file for each language, <code>.txt, in the form that crates/notepadex/build.rs
// puts into the desktop program: \u0001, the page's key, a line break and its HTML.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { sections } from "../content/docs/nav.mjs";
import { LANGS } from "../langs.mjs";

const out = process.argv[2];
if (!out) {
  console.error("Usage: node tools/help-pages.mjs <folder>");
  process.exit(1);
}
const docs = new URL("../content/docs/", import.meta.url);
// the program makes the Reference section itself
const guides = sections.filter((s) => s.slug !== "reference");
const keys = ["index", ...guides.flatMap((s) => [s.slug, ...s.pages.map((p) => `${s.slug}/${p}`)])];
mkdirSync(out, { recursive: true });
for (const { code } of LANGS) {
  if (code === "en") continue;
  const pages = keys
    .map((key) => [key, new URL(`${code}/${key}.html`, docs)])
    .filter(([, file]) => existsSync(file))
    .map(([key, file]) => `\u0001${key}\n${readFileSync(file, "utf8").replace(/\r\n/g, "\n")}`);
  writeFileSync(path.join(out, `${code}.txt`), pages.join(""));
}
console.log(`Help Book: ${LANGS.length - 1} languages in ${out}`);
