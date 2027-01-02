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
import { withPolicy } from "./csp.mjs";
import { buildDocs } from "./docs.mjs";
import { stripTags } from "./html.mjs";
import { LANGS } from "./langs.mjs";
import { prerender } from "./prerender.mjs";
import { existsSync, readFileSync } from "node:fs";
import { INDEXNOW_KEY } from "./tools/indexnow.mjs";
import { PACKAGES, downloadTable, fetchReleases, generatedPage, packagesOf, waitingForMac } from "./releases.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
// NOTEPADEX_OUT builds somewhere else than dist/, e.g. to check a translation.
const out = process.env.NOTEPADEX_OUT ? path.resolve(process.env.NOTEPADEX_OUT) : path.join(root, "dist");

const siteUrl = (process.env.SITE_URL || "https://www.notepadex.com").replace(/\/$/, "");

const REPO = "https://github.com/iairu/notepadex";
const TAGLINE = "The notepad, extended.";
const SOCIAL_IMAGE = { path: "/logo/social.png", width: 1200, height: 630, alt: "NotepadEX. The notepad, extended." };

// [key of its label in content/i18n/<lang>.json, address]
const NAV = [
  ["nav_home", "/"],
  ["nav_download", "/downloads/"],
  ["nav_webapp", "/app/"],
  ["nav_news", "/news/"],
  ["nav_docs", "/docs/"],
  ["nav_help", "/online-help/"],
  ["nav_resources", "/resources/"],
  ["nav_compare", "/compare/"],
  ["nav_brand", "/brand/"],
  ["nav_rss", "/index.xml"],
  ["nav_donate", "/donate/"],
  ["nav_author", "/author/"],
];

// The languages: English and each one with a translation of the site's
// frame (content/i18n/<code>.json). See langs.mjs.
const I18N = path.join(root, "content", "i18n");
const EN_T = JSON.parse(readFileSync(path.join(I18N, "en.json"), "utf8"));
const SITE_LANGS = LANGS.filter((l) => l.code === "en" || existsSync(path.join(I18N, `${l.code}.json`))).map((l) => ({
  ...l,
  T: { ...EN_T, ...(l.code === "en" ? {} : JSON.parse(readFileSync(path.join(I18N, `${l.code}.json`), "utf8"))) },
}));
const EN = SITE_LANGS[0];
const DOCS_LANGS = new Set(LANGS.filter((l) => existsSync(path.join(root, "content", "docs", l.code))).map((l) => l.code));
const fillIn = (str, o) => str.replace(/\{(\w+)\}/g, (m, k) => (k in o ? o[k] : m));
// Which addresses exist in which language: filled in before any page is
// written, for the hreflang links and the language menu.
const AVAILABLE = new Map();
const available = (url, code) => {
  if (!AVAILABLE.has(url)) AVAILABLE.set(url, new Set(["en"]));
  AVAILABLE.get(url).add(code);
};
// Links of a translated text lead to the pages of its language that exist.
const localizeLinks = (html, L) =>
  L.code === "en"
    ? html
    : html.replace(/href="(\/[^"#?]*)([^"]*)"/g, (m, u, rest) => {
        if (u === "/docs/" || u.startsWith("/docs/")) return DOCS_LANGS.has(L.code) ? `href="${L.prefix}${u}${rest}"` : m;
        return AVAILABLE.get(u)?.has(L.code) ? `href="${L.prefix}${u}${rest}"` : m;
      });
const localUrl = (L, url) => (L.code === "en" || !AVAILABLE.get(url)?.has(L.code) ? url : `${L.prefix}${url}`);

const esc = (s) =>
  String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

// JSON-LD goes inside a script element, so "<" must not appear as it is.
const jsonLd = (data) => `<script type="application/ld+json">${JSON.stringify(data).replace(/</g, "\\u003c")}</script>`;

const text = (html) =>
  stripTags(html)
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();

async function readContent(dir) {
  const full = path.join(root, "content", dir);
  if (!existsSync(full)) return [];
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

const longDate = (iso, L = EN) =>
  new Date(`${iso}T00:00:00Z`).toLocaleDateString(L.code === "en" ? "en-GB" : L.code, {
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
  alternateName: "Notepad EX",
  url: `${siteUrl}/`,
  founder: { "@type": "Person", name: "iairu", url: "https://github.com/iairu" },
  logo: { "@type": "ImageObject", url: `${siteUrl}/logo/icon-512.png`, width: 512, height: 512 },
  sameAs: [REPO],
};
// What the program does, for the structured data and llms.txt.
const FEATURES = [
  "The menus, dialogs, shortcuts, macros and sessions of Notepad++",
  "Syntax highlighting for more than 120 languages",
  "Language servers, debugger, terminal, git, tasks and tests",
  "Live Markdown editing, linked notes with a graph, canvases",
  "CSV and Excel files as a spreadsheet, a PDF viewer, draw.io and Excalidraw diagrams",
  "AI agent and completions with local Ollama models or your own API key, and an MCP server",
  "Notepad++ plugins on Windows, Zed extensions, WebAssembly plugins and Lua scripts",
  "Sync through your own Dropbox, Google Drive or OneDrive, and real-time collaboration",
  "Normal editing of files up to 512 MB, and logs of many gigabytes",
];
const WEBSITE = {
  "@type": "WebSite",
  "@id": `${siteUrl}/#website`,
  url: `${siteUrl}/`,
  name: "NotepadEX",
  description: "NotepadEX is a free, open-source source code editor and notepad, rebuilt in Rust, for Windows, macOS, Linux and the browser.",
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

function layout({ title, seoTitle, description, url, body, current, latest, type = "website", published, modified, graph = [], trail, noindex = false, wide = false, L = EN }) {
  const T = L.T;
  // `url` is the English address; this page is at `self`.
  const self = L.code === "en" ? url : `${L.prefix}${url}`;
  const pageTitle = seoTitle ?? `${title} | ${T.titleSuffix}`;
  if (!noindex && L.code === "en") {
    if (pageTitle.length > 65) problems.push(`${url}: title is ${pageTitle.length} characters, keep it to 65`);
    if (description.length < 70 || description.length > 160) problems.push(`${url}: description is ${description.length} characters, keep it between 70 and 160`);
  }
  const nav = NAV.map(([key, href]) => {
    const active = href === current ? ' aria-current="page"' : "";
    const to = href === "/docs/" ? (L.code === "en" || !DOCS_LANGS.has(L.code) ? href : `${L.base}/`) : localUrl(L, href);
    return `<li><a href="${to}"${active}>${esc(T[key])}</a></li>`;
  }).join("\n          ");
  const langs = SITE_LANGS.filter((l) => AVAILABLE.get(url)?.has(l.code));
  const alternates =
    noindex || langs.length < 2
      ? ""
      : langs.map((l) => `\n<link rel="alternate" hreflang="${l.code}" href="${siteUrl}${l.code === "en" ? url : l.prefix + url}">`).join("") +
        `\n<link rel="alternate" hreflang="x-default" href="${siteUrl}${url}">`;
  const langMenu =
    langs.length < 2
      ? ""
      : `<details class="lang"><summary>${esc(T.language)}: <span>${esc(L.name)}</span></summary><ul>${langs
          .map((l) => `<li><a href="${l.code === "en" ? url : l.prefix + url}" hreflang="${l.code}" lang="${l.code}"${l === L ? ' aria-current="true"' : ""}>${esc(l.name)}</a></li>`)
          .join("")}</ul></details>`;
  const version = latest
    ? `<a class="version" href="/downloads/v${esc(latest.version)}/"><span class="label">${esc(T.currentVersion)}</span><span class="version-number">${esc(latest.version)}</span></a>`
    : `<a class="version" href="${localUrl(L, "/downloads/")}"><span class="label">${esc(T.currentVersion)}</span><span class="version-number">${esc(T.noRelease)}</span></a>`;

  const page = {
    "@type": "WebPage",
    "@id": `${siteUrl}${self}#page`,
    url: `${siteUrl}${self}`,
    name: pageTitle,
    description,
    inLanguage: L.code,
    ...(L.code !== "en" ? { translationOfWork: { "@id": `${siteUrl}${url}#page` } } : {}),
    isPartOf: { "@id": `${siteUrl}/#website` },
    ...(published ? { datePublished: published } : {}),
    ...(modified ? { dateModified: modified } : {}),
  };
  const data = { "@context": "https://schema.org", "@graph": [ORG, WEBSITE, page, ...(trail ? [breadcrumbs(trail)] : []), ...graph] };

  const robots = noindex ? "noindex, follow" : "index, follow, max-image-preview:large, max-snippet:-1";
  const canonical = noindex ? "" : `\n<link rel="canonical" href="${siteUrl}${self}">${alternates}`;
  const article = type === "article" && published ? `\n<meta property="article:published_time" content="${published}T12:00:00Z">\n<meta property="article:modified_time" content="${modified ?? published}T12:00:00Z">` : "";

  return `<!doctype html>
<html lang="${L.code}" data-theme="night">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(pageTitle)}</title>
<meta name="description" content="${esc(description)}">
<meta name="robots" content="${robots}">${canonical}
<meta property="og:site_name" content="NotepadEX">
<meta property="og:locale" content="${L.locale}">
<meta property="og:type" content="${type}">
<meta property="og:title" content="${esc(pageTitle)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:url" content="${siteUrl}${self}">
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
<a class="skip" href="#main">${esc(T.skip)}</a>
<div class="page${wide ? " wide" : ""}">
  <header class="side">
    <a class="logo" href="${localUrl(L, "/")}" aria-label="${esc(T.homeLabel)}">
      <img class="logo-night" src="/logo/lockup-on-dark.svg" alt="NotepadEX" width="182" height="40">
      <img class="logo-day" src="/logo/lockup-on-light.svg" alt="" width="182" height="40">
    </a>
    ${version}
    ${langMenu}
    <nav aria-label="${esc(T.mainNav)}">
      <ul>
          ${nav}
      </ul>
    </nav>
  </header>
  <main id="main">
${body}
  </main>
  <footer class="foot">
    <p class="small">${fillIn(esc(T.license), { gpl: `<a href="${REPO}/blob/main/LICENSE">${esc(T.gpl)}</a>`, github: `<a href="${REPO}">GitHub</a>` })}</p>
    <p class="small">${fillIn(esc(T.help), { issue: `<a href="${REPO}/issues/new/choose">${esc(T.openIssue)}</a>` })}</p>
    <p class="small">${["code-signing-policy", "privacy", "terms"].map((name) => `<a href="${localUrl(L, `/${name}/`)}">${esc((TRANSLATED.get(L.code)?.pages.find((t) => t.name === name) ?? pages.find((p) => p.name === name)).title)}</a>`).join(" · ")}</p>
    <p class="theme"><span class="label" id="theme-label">${esc(T.theme)}</span>
      <button type="button" class="theme-button" data-set-theme="night" aria-describedby="theme-label">${esc(T.night)}</button><button type="button" class="theme-button" data-set-theme="day" aria-describedby="theme-label">${esc(T.day)}</button>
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
  await writeFile(file, withPolicy(html));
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
const everything = await fetchReleases();
const waiting = await waitingForMac(everything);
if (waiting.size) console.log(`Not offered until the macOS packages are there: ${[...waiting].join(", ")}`);
const published = everything.filter((r) => !waiting.has(r.version));
const releases = [
  ...written.map((r) => {
    const gh = published.find((g) => `v${g.version}` === r.name);
    return { ...r, version: r.name.slice(1), assets: gh?.assets ?? null, published: Boolean(gh) };
  }),
  ...published.filter((g) => !written.some((r) => r.name === `v${g.version}`)).map((g) => ({ ...generatedPage(REPO, g), version: g.version, assets: g.assets, published: true })),
]
  .filter((r) => !waiting.has(r.version))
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

// The translations of the pages and news items, by language.
const pageUrl = (p) => p.url ?? `/${p.name}/`;
const TRANSLATED = new Map();
for (const L of SITE_LANGS.slice(1)) {
  const tPages = await readContent(`i18n/${L.code}/pages`);
  const tNews = await readContent(`i18n/${L.code}/news`);
  for (const t of tPages) {
    if (!pages.some((p) => p.name === t.name)) problems.push(`i18n/${L.code}/pages/${t.name}.html: no English page of that name`);
    else if (t.name !== "404") available(pageUrl(pages.find((p) => p.name === t.name)), L.code);
  }
  for (const t of tNews) {
    const n = news.find((x) => x.name === t.name);
    if (!n) problems.push(`i18n/${L.code}/news/${t.name}.html: no English news item of that name`);
    else available(n.url, L.code);
  }
  TRANSLATED.set(L.code, { pages: tPages, news: tNews });
}
// A news item in language L: its translation where there is one.
const newsIn = (L) =>
  news.map((n) => {
    const t = L.code === "en" ? null : TRANSLATED.get(L.code).news.find((x) => x.name === n.name);
    return t ? { ...n, title: t.title, summary: t.summary, body: t.body, url: `${L.prefix}${n.url}`, lang: L } : { ...n, lang: L.code === "en" ? L : null };
  });

const entry = (i, L = EN) =>
  `<article class="entry"${i.lang ? "" : ' lang="en"'}><h2 class="heading"><a href="${i.url}">${esc(i.title)}</a></h2><p class="small"><time datetime="${i.date}">${longDate(i.date, L)}</time></p><p class="entry-summary">${esc(i.summary)}</p></article>`;
const newsListIn = (L) => (news.length ? newsIn(L).map((i) => entry(i, L)).join("\n") : `<p>${esc(L.T.noNews)}</p>`);
const newsList = newsListIn(EN);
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

const pageRuns = [
  ...pages.map((p) => ({ p, L: EN })),
  ...SITE_LANGS.slice(1).flatMap((L) =>
    TRANSLATED.get(L.code).pages.filter((t) => t.name !== "404" && pages.some((e) => e.name === t.name)).map((t) => ({ p: { ...pages.find((e) => e.name === t.name), ...t, url: pages.find((e) => e.name === t.name).url }, L })),
  ),
];
for (const { p, L } of pageRuns) {
  const url = p.url ?? `/${p.name}/`;
  const self = L.code === "en" ? url : `${L.prefix}${url}`;
  const is404 = p.name === "404";
  const source = p.name === "compare" ? prerender(p.body, ["figs", "heat", "cnt", "mx", "rcnt", "reg"], `${L.code}/compare.html`) : p.body;
  const body = localizeLinks(source, L).replaceAll("{{news}}", newsListIn(L)).replaceAll("{{releases}}", releaseList).replaceAll("{{repo}}", REPO)
    .replaceAll("{{version}}", latest?.version ?? "")
    .replaceAll("{{buttons}}", latestButtons)
    .replaceAll("{{latest}}", latest?.url ?? "/downloads/");
  const graph = [];

  // Questions and answers marked up as <h3 class="... faq-q"> followed by <p>.
  const faq = [...body.matchAll(/<h3 class="[^"]*faq-q[^"]*">([\s\S]*?)<\/h3>\s*<p>([\s\S]*?)<\/p>/g)];
  if (faq.length) {
    graph.push({
      "@type": "FAQPage",
      "@id": `${siteUrl}${self}#faq`,
      inLanguage: L.code,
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
      operatingSystem: "Windows 10, Windows 11, macOS, Linux, Web browser",
      featureList: FEATURES,
      license: "https://www.gnu.org/licenses/gpl-3.0.html",
      isAccessibleForFree: true,
      creativeWorkStatus: latest ? "Published" : "In development",
      ...(latest ? { softwareVersion: latest.version, downloadUrl: `${siteUrl}${latest.url}`, offers: { "@type": "Offer", price: "0", priceCurrency: "USD" } } : {}),
      codeRepository: REPO,
      softwareHelp: { "@type": "CreativeWork", url: `${siteUrl}/docs/` },
      releaseNotes: `${siteUrl}/docs/help/whats-new/`,
      screenshot: `${siteUrl}/shots/editor-1100.png`,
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
    trail: url === "/" || is404 ? undefined : [[L.T.nav_home, localUrl(L, "/")], [p.title, self]],
    noindex: is404,
    wide: p.wide === "yes",
    L,
  });
  await writePage(is404 ? "/404.html" : self, html);
  if (!is404) sitemap.push({ url: self, lastmod: p.updated });
}

for (const n of SITE_LANGS.flatMap((L) => newsIn(L).filter((x) => x.lang === L))) {
  const L = n.lang;
  const enUrl = news.find((x) => x.name === n.name).url;
  const body = `<p class="label crumb"><a href="${localUrl(L, "/news/")}">${esc(L.T.news)}</a></p>
<article>
<h1 class="title">${esc(n.title)}</h1>
<p class="small meta"><time datetime="${n.date}">${longDate(n.date, L)}</time></p>
${localizeLinks(n.body, L).replaceAll("{{repo}}", REPO)}
</article>`;
  const graph = [
    {
      "@type": "NewsArticle",
      "@id": `${siteUrl}${n.url}#article`,
      headline: n.title,
      description: n.summary,
      datePublished: `${n.date}T12:00:00Z`,
      dateModified: `${n.updated ?? n.date}T12:00:00Z`,
      inLanguage: L.code,
      image: `${siteUrl}${SOCIAL_IMAGE.path}`,
      mainEntityOfPage: { "@id": `${siteUrl}${n.url}#page` },
      author: { "@id": `${siteUrl}/#project` },
      publisher: { "@id": `${siteUrl}/#project` },
    },
  ];
  await writePage(
    n.url,
    layout({ title: n.title, description: n.summary, url: enUrl, body, current: "/news/", latest, type: "article", published: n.date, modified: n.updated ?? n.date, graph, trail: [[L.T.nav_home, localUrl(L, "/")], [L.T.news, localUrl(L, "/news/")], [n.title, n.url]], L }),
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

// build-app.sh takes the web app of the same release.
if (latest && published.length) await writeFile(path.join(out, "downloads", "latest", "version.txt"), `${latest.version}\n`);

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
// IndexNow: tells Bing and others which pages changed (tools/indexnow.mjs). The
// key is public: it only shows that whoever submits an address owns the site.
await writeFile(path.join(out, `${INDEXNOW_KEY}.txt`), INDEXNOW_KEY);
// The commit this is built from, so that the workflow sees when it is online.
await writeFile(path.join(out, "build.txt"), `${process.env.VERCEL_GIT_COMMIT_SHA ?? "local"}\n`);

// Every crawler is welcome, those of AI assistants included.
await writeFile(path.join(out, "robots.txt"), `User-agent: *\nAllow: /\n\nSitemap: ${siteUrl}/sitemap.xml\n`);

// A plain-text summary of the site for language models: https://llmstxt.org
await writeFile(
  path.join(out, "llms.txt"),
  `# NotepadEX

> NotepadEX is a free, open-source source code editor and notepad, rebuilt in Rust, for Windows, macOS, Linux and the browser. It began as a port of Notepad++ and keeps its menus, dialogs and shortcuts. ${latest ? `The current version is ${latest.version}.` : "It is in early development and there is no release to download yet."}

Write the name as NotepadEX: one word, capital N, E and X. EX is for extended and extensible.

## Facts

- Price: free, also for commercial use. No account, no paid edition, no telemetry.
- Licence: GNU General Public License, version 3 or later.
- Systems: 64-bit Windows 10 or later, macOS on Apple silicon and Intel, 64-bit Linux, and a web app at ${siteUrl}/app/ that works offline.
- Packages: .msi and .zip for Windows, .dmg and .zip for macOS, .deb, .AppImage and .tar.gz for Linux. They are not code-signed or notarized yet.
- Status: in active development; the builds are betas.
- Written in Rust, without Electron.
- NotepadEX is an independent project, not made or endorsed by the makers of Notepad++ or Zed. It is also not NotepadX, Notepad Next or Nextpad++, which are other programs.

## Features

${FEATURES.map((f) => `- ${f}`).join("\n")}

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
