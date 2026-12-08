// Builds the NotepadEX website into dist/. No dependencies: Node 20 or later.
//
//   node build.mjs
//
// content/pages/*.html      one file per page
// content/news/*.html       one file per news item, named YYYY-MM-DD-slug.html
// content/downloads/*.html  one file per release, named v<version>.html
// static/                   copied to dist/ as it is
//
// Each content file starts with "key: value" lines, then a line with "---",
// then the HTML of the page body.

import { cp, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(fileURLToPath(import.meta.url));
const out = path.join(root, "dist");

const host =
  process.env.SITE_URL ||
  (process.env.VERCEL_PROJECT_PRODUCTION_URL
    ? `https://${process.env.VERCEL_PROJECT_PRODUCTION_URL}`
    : "https://notepadex.vercel.app");
const siteUrl = host.replace(/\/$/, "");

const REPO = "https://github.com/iairu/notepadex";

const NAV = [
  ["Home", "/"],
  ["Download", "/downloads/"],
  ["News", "/news/"],
  ["Online Help", "/online-help/"],
  ["Resources", "/resources/"],
  ["RSS", "/index.xml"],
  ["Donate", "/donate/"],
  ["Author", "/author/"],
];

const esc = (s) =>
  String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

async function readContent(dir) {
  const full = path.join(root, "content", dir);
  const names = (await readdir(full)).filter((n) => n.endsWith(".html")).sort();
  const items = [];
  for (const name of names) {
    const text = await readFile(path.join(full, name), "utf8");
    const cut = text.indexOf("\n---\n");
    if (cut < 0) throw new Error(`${dir}/${name}: no "---" line after the header`);
    const meta = {};
    for (const line of text.slice(0, cut).split("\n")) {
      const m = line.match(/^([a-z]+):\s*(.*)$/);
      if (m) meta[m[1]] = m[2].trim();
    }
    if (!meta.title) throw new Error(`${dir}/${name}: no title`);
    items.push({ ...meta, name: name.replace(/\.html$/, ""), body: text.slice(cut + 5).trim() });
  }
  return items;
}

// "8.10.2" sorts after "8.9.9".
function compareVersions(a, b) {
  const pa = a.split(/[.-]/);
  const pb = b.split(/[.-]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? "";
    const y = pb[i] ?? "";
    const nx = Number(x);
    const ny = Number(y);
    const both = x !== "" && y !== "" && !Number.isNaN(nx) && !Number.isNaN(ny);
    const d = both ? nx - ny : x.localeCompare(y);
    if (d !== 0) return d;
  }
  return 0;
}

const longDate = (iso) =>
  new Date(`${iso}T00:00:00Z`).toLocaleDateString("en-GB", {
    day: "numeric",
    month: "long",
    year: "numeric",
    timeZone: "UTC",
  });

function layout({ title, description, url, body, current, latest }) {
  const pageTitle = url === "/" ? "NotepadEX. The notepad, extended." : `${title} | NotepadEX`;
  const nav = NAV.map(([label, href]) => {
    const active = href === current ? ' aria-current="page"' : "";
    return `<li><a href="${href}"${active}>${label}</a></li>`;
  }).join("\n          ");
  const version = latest
    ? `<a class="version" href="/downloads/v${esc(latest.version)}/"><span class="label">Current version</span><span class="version-number">${esc(latest.version)}</span></a>`
    : `<a class="version" href="/downloads/"><span class="label">Current version</span><span class="version-number">No release yet</span></a>`;

  return `<!doctype html>
<html lang="en" data-theme="night">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(pageTitle)}</title>
<meta name="description" content="${esc(description)}">
<link rel="canonical" href="${siteUrl}${url}">
<meta property="og:title" content="${esc(pageTitle)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:type" content="website">
<meta property="og:url" content="${siteUrl}${url}">
<meta property="og:image" content="${siteUrl}/logo/banner.png">
<meta name="twitter:card" content="summary_large_image">
<meta name="color-scheme" content="dark light">
<link rel="icon" href="/favicon.ico" sizes="any">
<link rel="icon" href="/logo/mark-small.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/logo/icon-256.png">
<link rel="alternate" type="application/rss+xml" title="NotepadEX news" href="/index.xml">
<link rel="preload" href="/fonts/jetbrains-mono-latin-800-normal.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/css/tokens.css">
<link rel="stylesheet" href="/css/site.css">
<script>
try { var t = localStorage.getItem("theme"); if (t === "day" || t === "night") document.documentElement.dataset.theme = t; } catch (e) {}
</script>
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<div class="page">
  <header class="side">
    <a class="logo" href="/" aria-label="NotepadEX home">
      <img class="logo-night" src="/logo/lockup-on-dark.svg" alt="NotepadEX" width="182" height="40">
      <img class="logo-day" src="/logo/lockup-on-light.svg" alt="NotepadEX" width="182" height="40">
    </a>
    ${version}
    <nav aria-label="Main navigation">
      <ul>
          ${nav}
      </ul>
    </nav>
  </header>
  <main id="main">
${body}
  </main>
  <footer class="foot">
    <p class="small">NotepadEX is free software under the <a href="${REPO}/blob/main/LICENSE">GNU General Public License, version 3</a>. Source code on <a href="${REPO}">GitHub</a>.</p>
    <p class="small">NotepadEX is an independent project. It is not affiliated with or endorsed by Notepad++ or its author.</p>
    <p class="theme"><span class="label" id="theme-label">Theme</span>
      <button type="button" class="theme-button" data-set-theme="night" aria-describedby="theme-label">Night</button><button type="button" class="theme-button" data-set-theme="day" aria-describedby="theme-label">Day</button>
    </p>
  </footer>
</div>
<script>
(function () {
  var buttons = document.querySelectorAll("[data-set-theme]");
  function show() {
    var now = document.documentElement.dataset.theme;
    buttons.forEach(function (b) { b.setAttribute("aria-pressed", String(b.dataset.setTheme === now)); });
  }
  buttons.forEach(function (b) {
    b.addEventListener("click", function () {
      document.documentElement.dataset.theme = b.dataset.setTheme;
      try { localStorage.setItem("theme", b.dataset.setTheme); } catch (e) {}
      show();
    });
  });
  show();
})();
</script>
</body>
</html>
`;
}

async function writePage(url, html) {
  const file = url.endsWith("/") ? path.join(out, url, "index.html") : path.join(out, url);
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, html);
}

const pages = await readContent("pages");
const news = (await readContent("news"))
  .map((n) => {
    const m = n.name.match(/^(\d{4}-\d{2}-\d{2})-(.+)$/);
    if (!m) throw new Error(`news/${n.name}: name it YYYY-MM-DD-slug.html`);
    return { ...n, date: m[1], slug: m[2], url: `/news/${m[2]}/` };
  })
  .sort((a, b) => b.date.localeCompare(a.date) || Number(b.order ?? 0) - Number(a.order ?? 0));
const releases = (await readContent("downloads"))
  .map((r) => {
    if (!/^v\d/.test(r.name)) throw new Error(`downloads/${r.name}: name it v<version>.html`);
    if (!r.date) throw new Error(`downloads/${r.name}: no date`);
    return { ...r, version: r.name.slice(1), url: `/downloads/${r.name}/` };
  })
  .sort((a, b) => compareVersions(b.version, a.version));
const latest = releases.find((r) => !r.version.includes("-")) ?? releases[0];

const newsList = news.length
  ? news
      .map(
        (n) =>
          `<article class="entry"><h2 class="heading"><a href="${n.url}">${esc(n.title)}</a></h2><p class="small"><time datetime="${n.date}">${longDate(n.date)}</time></p></article>`,
      )
      .join("\n")
  : `<p>No news yet.</p>`;
const releaseList = releases.length
  ? releases
      .map(
        (r) =>
          `<article class="entry"><h2 class="heading"><a href="${r.url}">${esc(r.title)}</a></h2><p class="small"><time datetime="${r.date}">${longDate(r.date)}</time></p></article>`,
      )
      .join("\n")
  : `<div class="notice"><p class="label">No releases yet</p><p>NotepadEX is in early development and there is nothing to download today. The first Windows release will be listed here.</p></div>`;

await rm(out, { recursive: true, force: true });
await mkdir(out, { recursive: true });
await cp(path.join(root, "static"), out, { recursive: true });

for (const p of pages) {
  const url = p.url ?? `/${p.name}/`;
  const body = p.body.replaceAll("{{news}}", newsList).replaceAll("{{releases}}", releaseList).replaceAll("{{repo}}", REPO);
  const html = layout({ title: p.title, description: p.summary ?? "", url, body, current: url, latest });
  await writePage(p.name === "404" ? "/404.html" : url, html);
}

for (const n of news) {
  const body = `<p class="label crumb"><a href="/news/">News</a></p>
<h1 class="title">${esc(n.title)}</h1>
<p class="small meta"><time datetime="${n.date}">${longDate(n.date)}</time></p>
${n.body.replaceAll("{{repo}}", REPO)}`;
  await writePage(n.url, layout({ title: n.title, description: n.summary ?? "", url: n.url, body, current: "/news/", latest }));
}

for (const r of releases) {
  const body = `<p class="label crumb"><a href="/downloads/">Downloads</a></p>
<h1 class="title">${esc(r.title)}</h1>
<p class="small meta">Release date: <time datetime="${r.date}">${longDate(r.date)}</time></p>
${r.body.replaceAll("{{repo}}", REPO).replaceAll("{{version}}", r.version)}`;
  await writePage(r.url, layout({ title: r.title, description: r.summary ?? "", url: r.url, body, current: "/downloads/", latest }));
}

const feedItems = [
  ...news.map((n) => ({ title: n.title, url: n.url, date: n.date, summary: n.summary ?? "" })),
  ...releases.map((r) => ({ title: r.title, url: r.url, date: r.date, summary: r.summary ?? "" })),
].sort((a, b) => b.date.localeCompare(a.date));
const rssDate = (iso) => new Date(`${iso}T12:00:00Z`).toUTCString();
await writeFile(
  path.join(out, "index.xml"),
  `<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>NotepadEX</title>
<link>${siteUrl}/</link>
<description>News and releases of NotepadEX, a Rust recreation of Notepad++.</description>
<language>en</language>
<atom:link href="${siteUrl}/index.xml" rel="self" type="application/rss+xml"/>
${feedItems
  .map(
    (i) => `<item>
<title>${esc(i.title)}</title>
<link>${siteUrl}${i.url}</link>
<guid>${siteUrl}${i.url}</guid>
<pubDate>${rssDate(i.date)}</pubDate>
<description>${esc(i.summary)}</description>
</item>`,
  )
  .join("\n")}
</channel>
</rss>
`,
);

const urls = [
  ...pages.filter((p) => p.name !== "404").map((p) => p.url ?? `/${p.name}/`),
  ...news.map((n) => n.url),
  ...releases.map((r) => r.url),
];
await writeFile(
  path.join(out, "sitemap.xml"),
  `<?xml version="1.0" encoding="utf-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${urls.map((u) => `<url><loc>${siteUrl}${u}</loc></url>`).join("\n")}
</urlset>
`,
);
await writeFile(path.join(out, "robots.txt"), `User-agent: *\nAllow: /\nSitemap: ${siteUrl}/sitemap.xml\n`);

console.log(`Built ${pages.length} pages, ${news.length} news items and ${releases.length} releases into dist/ for ${siteUrl}`);
