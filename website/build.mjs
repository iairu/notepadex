// Builds the NotepadEX website into dist/. No dependencies: Node 20 or later.
//
//   node build.mjs
//
// content/pages/*.html      one file per page
// content/news/*.html       one file per news item, named YYYY-MM-DD-slug.html
// content/downloads/*.html  one file per release, named v<version>.html. A
//                           release published on GitHub without one gets a
//                           page made from its files and notes (releases.mjs).
// static/                   copied to dist/ as it is
// ../docs/brand/            the brand book, published under /brand/
// content/docs/             the documentation, published under /docs/ (docs.mjs)
//
// Each content file starts with "key: value" lines, then a line with "---",
// then the HTML of the page body. "wide: yes" in the header lets the page use
// the full width beside the menu column.

import { createHash } from "node:crypto";
import { cp, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { brandPages } from "./brand.mjs";
import { buildDocs } from "./docs.mjs";
import { PACKAGES, downloadTable, fetchReleases, generatedPage, packagesOf } from "./releases.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const out = path.join(root, "dist");

const siteUrl = (process.env.SITE_URL || "https://www.notepadex.com").replace(/\/$/, "");

const REPO = "https://github.com/iairu/notepadex";
const TAGLINE = "The notepad, extended.";
const SOCIAL_IMAGE = { path: "/logo/social.png", width: 1200, height: 630, alt: "NotepadEX. The notepad, extended." };

const NAV = [
  ["Home", "/"],
  ["Download", "/downloads/"],
  ["Web App", "/app/"],
  ["News", "/news/"],
  ["Docs", "/docs/"],
  ["Online Help", "/online-help/"],
  ["Resources", "/resources/"],
  ["Comparison", "/compare/"],
  ["Brand", "/brand/"],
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

// JSON-LD goes inside a script element, so "<" must not appear as it is.
const jsonLd = (data) => `<script type="application/ld+json">${JSON.stringify(data).replace(/</g, "\\u003c")}</script>`;

const text = (html) =>
  html
    .replace(/<[^>]+>/g, "")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();

async function readContent(dir) {
  const full = path.join(root, "content", dir);
  const names = (await readdir(full)).filter((n) => n.endsWith(".html")).sort();
  const items = [];
  for (const name of names) {
    const raw = await readFile(path.join(full, name), "utf8");
    const cut = raw.indexOf("\n---\n");
    if (cut < 0) throw new Error(`${dir}/${name}: no "---" line after the header`);
    const meta = {};
    for (const line of raw.slice(0, cut).split("\n")) {
      const m = line.match(/^([a-z]+):\s*(.*)$/);
      if (m) meta[m[1]] = m[2].trim();
    }
    if (!meta.title) throw new Error(`${dir}/${name}: no title`);
    if (!meta.summary) throw new Error(`${dir}/${name}: no summary`);
    items.push({ ...meta, name: name.replace(/\.html$/, ""), body: raw.slice(cut + 5).trim() });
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

// Structured data that is the same on every page.
const ORG = {
  "@type": "Organization",
  "@id": `${siteUrl}/#project`,
  name: "NotepadEX",
  url: `${siteUrl}/`,
  logo: { "@type": "ImageObject", url: `${siteUrl}/logo/icon-512.png`, width: 512, height: 512 },
  sameAs: [REPO],
};
const WEBSITE = {
  "@type": "WebSite",
  "@id": `${siteUrl}/#website`,
  url: `${siteUrl}/`,
  name: "NotepadEX",
  description: "NotepadEX is Notepad rebuilt in Rust.",
  inLanguage: "en",
  publisher: { "@id": `${siteUrl}/#project` },
};

function breadcrumbs(trail) {
  return {
    "@type": "BreadcrumbList",
    itemListElement: trail.map(([name, url], i) => ({
      "@type": "ListItem",
      position: i + 1,
      name,
      item: `${siteUrl}${url}`,
    })),
  };
}

const problems = [];
let cssHref = "";

function layout({ title, seoTitle, description, url, body, current, latest, type = "website", published, modified, graph = [], trail, noindex = false, wide = false }) {
  const pageTitle = seoTitle ?? `${title} | NotepadEX`;
  if (!noindex) {
    if (pageTitle.length > 65) problems.push(`${url}: title is ${pageTitle.length} characters, keep it to 65`);
    if (description.length < 70 || description.length > 160) problems.push(`${url}: description is ${description.length} characters, keep it between 70 and 160`);
  }
  const nav = NAV.map(([label, href]) => {
    const active = href === current ? ' aria-current="page"' : "";
    return `<li><a href="${href}"${active}>${label}</a></li>`;
  }).join("\n          ");
  const version = latest
    ? `<a class="version" href="/downloads/v${esc(latest.version)}/"><span class="label">Current version</span><span class="version-number">${esc(latest.version)}</span></a>`
    : `<a class="version" href="/downloads/"><span class="label">Current version</span><span class="version-number">No release yet</span></a>`;

  const page = {
    "@type": "WebPage",
    "@id": `${siteUrl}${url}#page`,
    url: `${siteUrl}${url}`,
    name: pageTitle,
    description,
    inLanguage: "en",
    isPartOf: { "@id": `${siteUrl}/#website` },
    ...(published ? { datePublished: published } : {}),
    ...(modified ? { dateModified: modified } : {}),
  };
  const data = { "@context": "https://schema.org", "@graph": [ORG, WEBSITE, page, ...(trail ? [breadcrumbs(trail)] : []), ...graph] };

  const robots = noindex ? "noindex, follow" : "index, follow, max-image-preview:large, max-snippet:-1";
  const canonical = noindex ? "" : `\n<link rel="canonical" href="${siteUrl}${url}">`;
  const article = type === "article" && published ? `\n<meta property="article:published_time" content="${published}T12:00:00Z">` : "";

  return `<!doctype html>
<html lang="en" data-theme="night">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(pageTitle)}</title>
<meta name="description" content="${esc(description)}">
<meta name="robots" content="${robots}">${canonical}
<meta property="og:site_name" content="NotepadEX">
<meta property="og:locale" content="en_GB">
<meta property="og:type" content="${type}">
<meta property="og:title" content="${esc(pageTitle)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:url" content="${siteUrl}${url}">
<meta property="og:image" content="${siteUrl}${SOCIAL_IMAGE.path}">
<meta property="og:image:type" content="image/png">
<meta property="og:image:width" content="${SOCIAL_IMAGE.width}">
<meta property="og:image:height" content="${SOCIAL_IMAGE.height}">
<meta property="og:image:alt" content="${esc(SOCIAL_IMAGE.alt)}">${article}
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="${esc(pageTitle)}">
<meta name="twitter:description" content="${esc(description)}">
<meta name="twitter:image" content="${siteUrl}${SOCIAL_IMAGE.path}">
<meta name="twitter:image:alt" content="${esc(SOCIAL_IMAGE.alt)}">
<meta name="color-scheme" content="dark light">
<meta name="theme-color" content="#0d0d12">
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/logo/mark-small.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="alternate" type="application/rss+xml" title="NotepadEX news and releases" href="/index.xml">
<link rel="preload" href="/fonts/jetbrains-mono-latin-800-normal.woff2" as="font" type="font/woff2" crossorigin>
<link rel="preload" href="/fonts/jetbrains-mono-latin-700-normal.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${cssHref}">
<script>
try { var t = localStorage.getItem("theme"); if (t === "day" || t === "night") document.documentElement.dataset.theme = t; } catch (e) {}
</script>
${jsonLd(data)}
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<div class="page${wide ? " wide" : ""}">
  <header class="side">
    <a class="logo" href="/" aria-label="NotepadEX home">
      <img class="logo-night" src="/logo/lockup-on-dark.svg" alt="NotepadEX" width="182" height="40">
      <img class="logo-day" src="/logo/lockup-on-light.svg" alt="" width="182" height="40">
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
    <p class="small">Need help? <a href="${REPO}/issues/new/choose">Open a new issue on GitHub</a> and we will get back to you.</p>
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
const written = await readContent("downloads");
for (const r of written) {
  if (!/^v\d/.test(r.name)) throw new Error(`downloads/${r.name}: name it v<version>.html`);
  if (!r.date) throw new Error(`downloads/${r.name}: no date`);
}
// The releases on GitHub. A hand-written page wins over a generated one; the
// files GitHub lists are used for the download buttons and tables either way.
const published = await fetchReleases();
const releases = [
  ...written.map((r) => {
    const gh = published.find((g) => `v${g.version}` === r.name);
    return { ...r, version: r.name.slice(1), assets: gh?.assets ?? null, published: Boolean(gh) };
  }),
  ...published.filter((g) => !written.some((r) => r.name === `v${g.version}`)).map((g) => ({ ...generatedPage(REPO, g), version: g.version, assets: g.assets, published: true })),
]
  .map((r) => ({ ...r, url: `/downloads/v${r.version}/` }))
  .sort((a, b) => compareVersions(b.version, a.version));
// The newest stable release whose files are out. Without an answer from
// GitHub, the newest hand-written page.
const stable = releases.filter((r) => !r.version.includes("-"));
const latest = (published.length ? stable.find((r) => r.published) : stable[0]) ?? releases[0];
if (latest) console.log(`Current version: ${latest.version}${published.length ? "" : " (GitHub not reached: from content/downloads/)"}`);
const latestButtons = latest
  ? packagesOf(latest)
      .filter((p) => p.button)
      .map((p, i) => `<a class="button${i ? "" : " primary"}" href="${REPO}/releases/download/v${latest.version}/${p.file(latest.version)}">${p.button}</a>`)
      .join("")
  : "";

const entry = (i) =>
  `<article class="entry"><h2 class="heading"><a href="${i.url}">${esc(i.title)}</a></h2><p class="small"><time datetime="${i.date}">${longDate(i.date)}</time></p><p class="entry-summary">${esc(i.summary)}</p></article>`;
const newsList = news.length ? news.map(entry).join("\n") : `<p>No news yet.</p>`;
const releaseList = releases.length
  ? releases.map(entry).join("\n")
  : `<div class="notice"><p class="label">No releases yet</p><p>NotepadEX is in early development and there is nothing to download today. The first Windows release will be listed here.</p></div>`;

await rm(out, { recursive: true, force: true });
await mkdir(out, { recursive: true });
await cp(path.join(root, "static"), out, { recursive: true });

// One stylesheet, named after its content so that it can be cached for good.
{
  const css = (await readFile(path.join(root, "static/css/tokens.css"), "utf8")) + "\n" + (await readFile(path.join(root, "static/css/site.css"), "utf8"));
  const hash = createHash("sha256").update(css).digest("hex").slice(0, 10);
  await rm(path.join(out, "css"), { recursive: true, force: true });
  await mkdir(path.join(out, "css"), { recursive: true });
  await writeFile(path.join(out, "css", `site.${hash}.css`), css);
  cssHref = `/css/site.${hash}.css`;
}

const sitemap = [];

for (const p of pages) {
  const url = p.url ?? `/${p.name}/`;
  const is404 = p.name === "404";
  const body = p.body.replaceAll("{{news}}", newsList).replaceAll("{{releases}}", releaseList).replaceAll("{{repo}}", REPO)
    .replaceAll("{{version}}", latest?.version ?? "")
    .replaceAll("{{buttons}}", latestButtons)
    .replaceAll("{{latest}}", latest?.url ?? "/downloads/");
  const graph = [];

  // Questions and answers marked up as <h3 class="... faq-q"> followed by <p>.
  const faq = [...body.matchAll(/<h3 class="[^"]*faq-q[^"]*">([\s\S]*?)<\/h3>\s*<p>([\s\S]*?)<\/p>/g)];
  if (faq.length) {
    graph.push({
      "@type": "FAQPage",
      "@id": `${siteUrl}${url}#faq`,
      mainEntity: faq.map((m) => ({ "@type": "Question", name: text(m[1]), acceptedAnswer: { "@type": "Answer", text: text(m[2]) } })),
    });
  }
  if (url === "/") {
    graph.push({
      "@type": "SoftwareApplication",
      "@id": `${siteUrl}/#software`,
      name: "NotepadEX",
      description: p.summary,
      url: `${siteUrl}/`,
      applicationCategory: "DeveloperApplication",
      applicationSubCategory: "Source code editor",
      operatingSystem: "Windows 10, Windows 11",
      license: "https://www.gnu.org/licenses/gpl-3.0.html",
      isAccessibleForFree: true,
      creativeWorkStatus: latest ? "Published" : "In development",
      ...(latest ? { softwareVersion: latest.version, downloadUrl: `${siteUrl}${latest.url}`, offers: { "@type": "Offer", price: "0", priceCurrency: "USD" } } : {}),
      codeRepository: REPO,
      programmingLanguage: "Rust",
      image: `${siteUrl}${SOCIAL_IMAGE.path}`,
      publisher: { "@id": `${siteUrl}/#project` },
    });
  }
  if (p.name === "news" && news.length) {
    graph.push({ "@type": "ItemList", itemListElement: news.map((n, i) => ({ "@type": "ListItem", position: i + 1, url: `${siteUrl}${n.url}`, name: n.title })) });
  }
  if (p.name === "downloads" && releases.length) {
    graph.push({ "@type": "ItemList", itemListElement: releases.map((r, i) => ({ "@type": "ListItem", position: i + 1, url: `${siteUrl}${r.url}`, name: r.title })) });
  }

  const html = layout({
    title: p.title,
    seoTitle: p.seotitle,
    description: p.summary,
    url,
    body,
    current: url,
    latest,
    modified: p.updated,
    graph,
    trail: url === "/" || is404 ? undefined : [["Home", "/"], [p.title, url]],
    noindex: is404,
    wide: p.wide === "yes",
  });
  await writePage(is404 ? "/404.html" : url, html);
  if (!is404) sitemap.push({ url, lastmod: p.updated });
}

for (const n of news) {
  const body = `<p class="label crumb"><a href="/news/">News</a></p>
<article>
<h1 class="title">${esc(n.title)}</h1>
<p class="small meta"><time datetime="${n.date}">${longDate(n.date)}</time></p>
${n.body.replaceAll("{{repo}}", REPO)}
</article>`;
  const graph = [
    {
      "@type": "NewsArticle",
      "@id": `${siteUrl}${n.url}#article`,
      headline: n.title,
      description: n.summary,
      datePublished: `${n.date}T12:00:00Z`,
      dateModified: `${n.updated ?? n.date}T12:00:00Z`,
      inLanguage: "en",
      image: `${siteUrl}${SOCIAL_IMAGE.path}`,
      mainEntityOfPage: { "@id": `${siteUrl}${n.url}#page` },
      author: { "@id": `${siteUrl}/#project` },
      publisher: { "@id": `${siteUrl}/#project` },
    },
  ];
  await writePage(
    n.url,
    layout({ title: n.title, description: n.summary, url: n.url, body, current: "/news/", latest, type: "article", published: n.date, modified: n.updated ?? n.date, graph, trail: [["Home", "/"], ["News", "/news/"], [n.title, n.url]] }),
  );
  sitemap.push({ url: n.url, lastmod: n.updated ?? n.date });
}

for (const r of releases) {
  const body = `<p class="label crumb"><a href="/downloads/">Downloads</a></p>
<h1 class="title">${esc(r.title)}</h1>
<p class="small meta">Release date: <time datetime="${r.date}">${longDate(r.date)}</time></p>
${r.body.replaceAll("{{downloads}}", downloadTable(REPO, r)).replaceAll("{{repo}}", REPO).replaceAll("{{version}}", r.version)}`;
  await writePage(
    r.url,
    layout({ title: r.title, description: r.summary, url: r.url, body, current: "/downloads/", latest, type: "article", published: r.date, modified: r.date, trail: [["Home", "/"], ["Downloads", "/downloads/"], [`v${r.version}`, r.url]] }),
  );
  sitemap.push({ url: r.url, lastmod: r.date });
}

// /downloads/latest/<package>/ sends to that file of the current version, so
// links elsewhere (the README) never need a new version number.
if (latest) {
  const links = [];
  // A package this release lacks (the macOS job can fail) sends to its page.
  const has = new Set(packagesOf(latest).map((p) => p.key));
  for (const p of PACKAGES) {
    const target = has.has(p.key) ? `${REPO}/releases/download/v${latest.version}/${p.file(latest.version)}` : `${siteUrl}${latest.url}`;
    if (has.has(p.key)) links.push(`<li><a href="/downloads/latest/${p.key}/">${esc(p.platform)}: ${esc(p.label)}</a></li>`);
    await writePage(
      `/downloads/latest/${p.key}/`,
      `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Download NotepadEX ${esc(latest.version)}</title><meta name="robots" content="noindex"><meta http-equiv="refresh" content="0; url=${esc(target)}"><link rel="canonical" href="${siteUrl}${latest.url}"></head><body><p><a href="${esc(target)}">Download NotepadEX ${esc(latest.version)}: ${esc(p.label)}</a></p></body></html>\n`,
    );
  }
  await writePage(
    "/downloads/latest/",
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>NotepadEX ${esc(latest.version)}</title><meta name="robots" content="noindex"><meta http-equiv="refresh" content="0; url=${latest.url}"><link rel="canonical" href="${siteUrl}${latest.url}"></head><body><p><a href="${latest.url}">NotepadEX ${esc(latest.version)}</a></p><ul>${links.join("")}</ul></body></html>\n`,
  );
}

// The brand book: docs/brand/README.md, one page per chapter, with its files.
{
  const brand = await brandPages({ brandDir: path.join(root, "..", "docs", "brand"), outDir: path.join(out, "brand", "assets"), repo: REPO });
  const tabs = (current) =>
    `<nav class="chapters" aria-label="Brand book chapters"><ul>${brand.pages
      .map((b) => `<li><a href="${b.url}"${b.url === current ? ' aria-current="page"' : ""}>${esc(b.nav)}</a></li>`)
      .join("")}</ul></nav>`;
  for (const [i, b] of brand.pages.entries()) {
    const prev = brand.pages[i - 1];
    const next = brand.pages[i + 1];
    const pager = `<nav class="pager" aria-label="Previous and next chapter">${prev ? `<a class="button" rel="prev" href="${prev.url}">Previous: ${esc(prev.nav)}</a>` : "<span></span>"}${next ? `<a class="button" rel="next" href="${next.url}">Next: ${esc(next.nav)}</a>` : ""}</nav>`;
    const body = `<p class="label crumb">${b.url === "/brand/" ? `Brand book, version ${esc(brand.version)}` : `<a href="/brand/">Brand book</a>`}</p>
${tabs(b.url)}
<article class="book">
${b.body}
</article>
${pager}`;
    const trail = b.url === "/brand/" ? [["Home", "/"], ["Brand book", "/brand/"]] : [["Home", "/"], ["Brand book", "/brand/"], [b.nav, b.url]];
    await writePage(b.url, layout({ title: b.title, seoTitle: b.seoTitle, description: b.summary, url: b.url, body, current: "/brand/", latest, modified: brand.updated, trail }));
    sitemap.push({ url: b.url, lastmod: brand.updated });
  }
}

// The documentation: content/docs/, built by docs.mjs.
const docs = await buildDocs({ root, out, siteUrl, repo: REPO, latest, socialImage: SOCIAL_IMAGE });
sitemap.push(...docs.sitemap);
problems.push(...docs.problems);

const feedItems = [
  ...news.map((n) => ({ title: n.title, url: n.url, date: n.date, summary: n.summary, category: "News" })),
  ...releases.map((r) => ({ title: r.title, url: r.url, date: r.date, summary: r.summary, category: "Release" })),
].sort((a, b) => b.date.localeCompare(a.date));
const rssDate = (iso) => new Date(`${iso}T12:00:00Z`).toUTCString();
await writeFile(
  path.join(out, "index.xml"),
  `<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>NotepadEX</title>
<link>${siteUrl}/</link>
<description>News and releases of NotepadEX, Notepad rebuilt in Rust.</description>
<language>en</language>${feedItems.length ? `\n<lastBuildDate>${rssDate(feedItems[0].date)}</lastBuildDate>` : ""}
<image><url>${siteUrl}/logo/icon-256.png</url><title>NotepadEX</title><link>${siteUrl}/</link></image>
<atom:link href="${siteUrl}/index.xml" rel="self" type="application/rss+xml"/>
${feedItems
  .map(
    (i) => `<item>
<title>${esc(i.title)}</title>
<link>${siteUrl}${i.url}</link>
<guid isPermaLink="true">${siteUrl}${i.url}</guid>
<pubDate>${rssDate(i.date)}</pubDate>
<category>${i.category}</category>
<description>${esc(i.summary)}</description>
</item>`,
  )
  .join("\n")}
</channel>
</rss>
`,
);

// The web app (static/app/, completed by build-app.sh).
sitemap.push({ url: "/app/" });

await writeFile(
  path.join(out, "sitemap.xml"),
  `<?xml version="1.0" encoding="utf-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${sitemap.map((s) => `<url><loc>${siteUrl}${s.url}</loc>${s.lastmod ? `<lastmod>${s.lastmod}</lastmod>` : ""}</url>`).join("\n")}
</urlset>
`,
);
await writeFile(path.join(out, "robots.txt"), `User-agent: *\nAllow: /\n\nSitemap: ${siteUrl}/sitemap.xml\n`);

// A plain-text summary of the site for language models: https://llmstxt.org
await writeFile(
  path.join(out, "llms.txt"),
  `# NotepadEX

> NotepadEX is Notepad rebuilt in Rust: familiar menus, dialogs and shortcuts. It is free software under the GNU General Public License, version 3. Windows is the first platform. ${latest ? `The current version is ${latest.version}.` : "It is in early development and there is no release to download yet."}

Write the name as NotepadEX: one word, capital N, E and X. EX is for extended and extensible.

## Pages

${pages
  .filter((p) => p.name !== "404")
  .map((p) => `- [${p.title}](${siteUrl}${p.url ?? `/${p.name}/`}): ${p.summary}`)
  .join("\n")}
- [Brand book](${siteUrl}/brand/): The NotepadEX logo, colours, type and voice, with the logo files to download.

## Documentation

${docs.llms.map((d) => `- [${d.section ? `${d.section}: ` : ""}${d.title}](${siteUrl}${d.url}): ${d.summary}`).join("\n")}

## News

${news.map((n) => `- [${n.title}](${siteUrl}${n.url}) (${n.date}): ${n.summary}`).join("\n")}

## Source

- [Source code](${REPO}): The NotepadEX repository on GitHub.
- [Support](${REPO}/issues/new/choose): GitHub issues are NotepadEX's main support. Open a new issue and we will get back to you.
- [RSS feed](${siteUrl}/index.xml): News and releases.
`,
);

if (problems.length) {
  console.error(problems.join("\n"));
  process.exit(1);
}
console.log(`Built ${sitemap.length} pages (${news.length} news items, ${releases.length} releases, ${docs.llms.length} docs pages in ${docs.languages} language${docs.languages === 1 ? "" : "s"}, ${docs.images} docs pictures) into dist/ for ${siteUrl}`);
