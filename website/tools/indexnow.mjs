// Tells search engines which pages of notepadex.com changed, through IndexNow
// (https://www.indexnow.org). Bing takes part, and the assistants that search
// with Bing see a change sooner. Only public addresses are sent.
//
//   node tools/indexnow.mjs <commit> <YYYY-MM-DD>
//
// Waits until the site is the one built from <commit>, then submits each page
// of its sitemap that changed on that day or later. --dry-run only lists them.

import { realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const INDEXNOW_KEY = "notepadex-indexnow";

const SITE = process.env.SITE_URL || "https://www.notepadex.com";

/** The addresses in `sitemap` that changed on `since` or later, and the home page. */
export function changedPages(sitemap, since) {
  const pages = [...sitemap.matchAll(/<url><loc>([^<]+)<\/loc>(?:<lastmod>([^<]+)<\/lastmod>)?<\/url>/g)];
  const urls = pages.filter(([, , day]) => day >= since).map(([, url]) => url);
  return [...new Set([`${SITE}/`, `${SITE}/downloads/`, ...urls])];
}

const get = async (file) => {
  const r = await fetch(`${SITE}${file}`, { cache: "no-store", signal: AbortSignal.timeout(20_000) });
  if (!r.ok) throw new Error(`${file}: ${r.status}`);
  return r.text();
};

async function main() {
  const dry = process.argv.includes("--dry-run");
  const [commit, since] = process.argv.slice(2).filter((a) => a !== "--dry-run");
  if (!commit || !/^\d{4}-\d\d-\d\d$/.test(since ?? "")) throw new Error("usage: indexnow.mjs <commit> <YYYY-MM-DD>");
  for (const end = Date.now() + 20 * 60_000; !dry; ) {
    const online = await get("/build.txt").catch(() => "");
    if (online.trim() === commit) break;
    if (Date.now() > end) throw new Error(`the site built from ${commit} is not online after 20 minutes`);
    await new Promise((r) => setTimeout(r, 20_000));
  }
  const urls = changedPages(await get("/sitemap.xml"), since);
  if (dry) return console.log(urls.join("\n"));
  // at most 10,000 addresses in one request
  for (let i = 0; i < urls.length; i += 10_000) {
    const r = await fetch("https://api.indexnow.org/indexnow", {
      method: "POST",
      headers: { "Content-Type": "application/json; charset=utf-8" },
      body: JSON.stringify({ host: new URL(SITE).host, key: INDEXNOW_KEY, keyLocation: `${SITE}/${INDEXNOW_KEY}.txt`, urlList: urls.slice(i, i + 10_000) }),
      signal: AbortSignal.timeout(60_000),
    });
    if (!r.ok) throw new Error(`IndexNow answered ${r.status}: ${(await r.text()).slice(0, 300)}`);
  }
  console.log(`Submitted ${urls.length} pages changed since ${since}.`);
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  // The site is online either way, so this never fails the workflow.
  await main().catch((e) => console.log(`::warning title=IndexNow::${e.message}`));
}
