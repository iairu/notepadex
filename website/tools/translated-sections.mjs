// Records which sections of the docs are translated, in content/docs/translated.json
// (see docs.mjs). Run it for the pages whose translations have every section of the
// English page again:
//   node tools/translated-sections.mjs code/git files/csv-tables

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { LANGS, headingIds, readPage } from "../docs.mjs";

const docs = new URL("../content/docs/", import.meta.url);
const file = new URL("translated.json", docs);
const lists = JSON.parse(readFileSync(file, "utf8"));
const pages = process.argv.slice(2);
if (!pages.length) {
  console.error("Usage: node tools/translated-sections.mjs <section>/<page> ...");
  process.exit(1);
}
for (const page of pages) {
  const ids = headingIds(readPage(new URL(`en/${page}.html`, docs)).body);
  for (const { code } of LANGS) {
    const own = new URL(`${code}/${page}.html`, docs);
    if (!existsSync(own)) continue;
    const n = headingIds(readPage(own).body).length;
    if (n !== ids.length) {
      console.error(`${code}/${page}.html: ${n} headings, English has ${ids.length}. Nothing was changed.`);
      process.exit(1);
    }
  }
  lists[page] = ids;
}
const lines = Object.keys(lists)
  .sort()
  .map((page) => `  ${JSON.stringify(page)}: ${JSON.stringify(lists[page])}`);
writeFileSync(file, `{\n${lines.join(",\n")}\n}\n`);
