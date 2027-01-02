// Builds the documentation at notepadex.com/docs from content/docs/. Called by
// build.mjs after the rest of the site, so it writes into the same dist/.
//
//   content/docs/nav.mjs                   the sections (the tabs under the
//                                          header) and the order of their pages
//   content/docs/en/index.html             the docs home (/docs/)
//   content/docs/en/<section>.html         a section's overview (/docs/<section>/)
//   content/docs/en/<section>/<page>.html  a page (/docs/<section>/<page>/)
//   content/docs/i18n/<lang>.json          the strings of the page frame
//   static/docs-img/                       the pictures (/docs-img/...)
//
// Each page starts with a front matter comment:
//   <!--
//   title: Find and replace        the h1
//   nav: Find and replace          a shorter label for the sidebar (optional)
//   seo: Find and replace in ...   the <title> before " | NotepadEX Docs" (optional)
//   description: ...               the meta description and the lede under the h1
//   new: 0.6.7                     a "New in 0.6.7" badge (optional), in the English
//                                  page only: the translations show it too
//   -->
// and is plain HTML after it, with a few extras:
//   <h2>/<h3> get ids from their text (unless they have one) and fill "On this page".
//   <div class="os"> holding <div data-os="windows,linux" data-label="...">...</div><!-- /panel -->
//     panels, closed with </div><!-- /os -->, becomes a platform selector. Keys:
//     windows, mac, linux, web. The visitor's choice is remembered for every page.
//   <img src="/docs-img/x.webp" alt="..."> gets its width and height, lazy loading
//     and async decoding. An image without alt stops the build.
//   <details class="faq"><summary>Q</summary>A</details> is also written as FAQPage data.
//   <ol class="steps"> numbered steps; with data-howto="Name" also HowTo data.
//   {{repo}}, {{issues}}, {{newissue}} and {{version}} are replaced.
//
// Translations live in content/docs/<lang>/ with the same files, served at
// /<lang>/docs/. A page missing in a language falls back to English, noindex.
// So does a section: content/docs/translated.json lists the headings (by id) that the
// translations of a page have, in their order. A heading of the English page that is
// not in the list shows in English, in its place, and one that the English page no
// longer has is left out. After translating a page, update its list:
//   node tools/translated-sections.mjs code/git

import { LANGS } from "./langs.mjs";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { withPolicy } from "./csp.mjs";
import { stripTags } from "./html.mjs";
import { execFileSync, execSync } from "node:child_process";
import { tmpdir } from "node:os";
import path from "node:path";

export { LANGS };

const OS_KEYS = ["windows", "mac", "linux", "web"];

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const strip = (s) =>
  stripTags(s.replace(/<\/?(p|li|td|th|tr|h[1-6]|div|pre|ul|ol|dd|dt|summary|figcaption|br)\b[^>]*>/gi, " "))
    .replace(/&nbsp;/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
const slugify = (s) => strip(s).toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 60);
const fill = (s, o) => s.replace(/\{(\w+)\}/g, (m, k) => (k in o ? o[k] : m));
const ldTag = (o) => `<script type="application/ld+json">${JSON.stringify(o).replace(/</g, "\\u003c")}</script>`;

function imageSize(file) {
  const b = readFileSync(file);
  if (b.toString("ascii", 1, 4) === "PNG") return [b.readUInt32BE(16), b.readUInt32BE(20)];
  if (b.toString("ascii", 0, 4) === "RIFF" && b.toString("ascii", 8, 12) === "WEBP") {
    const kind = b.toString("ascii", 12, 16);
    if (kind === "VP8X") return [1 + b.readUIntLE(24, 3), 1 + b.readUIntLE(27, 3)];
    if (kind === "VP8L") {
      const v = b.readUInt32LE(21);
      return [1 + (v & 0x3fff), 1 + ((v >> 14) & 0x3fff)];
    }
    if (kind === "VP8 ") return [b.readUInt16LE(26) & 0x3fff, b.readUInt16LE(28) & 0x3fff];
  }
  throw new Error(`unknown image format: ${file}`);
}

export function readPage(file) {
  const raw = readFileSync(file, "utf8").replace(/^\uFEFF/, "").replace(/\r\n/g, "\n");
  const m = raw.match(/^<!--\n([\s\S]*?)\n-->\n?/);
  if (!m) throw new Error(`${file}: no front matter`);
  const meta = {};
  for (const line of m[1].split("\n")) {
    const i = line.indexOf(":");
    if (i > 0) meta[line.slice(0, i).trim()] = line.slice(i + 1).trim();
  }
  if (!meta.title || !meta.description) throw new Error(`${file}: title and description are required`);
  return { ...meta, body: raw.slice(m[0].length) };
}

export const headingIds = (body) => {
  const ids = [];
  const used = new Set();
  body.replace(/<h([23])((?:\s[^>]*)?)>([\s\S]*?)<\/h\1>/g, (m, lvl, attrs, inner) => {
    let id = (attrs.match(/\sid="([^"]+)"/) || [])[1];
    if (!id) {
      id = slugify(inner) || "section";
      let n = 2;
      const base = id;
      while (used.has(id)) id = `${base}-${n++}`;
    }
    used.add(id);
    ids.push(id);
    return m;
  });
  return ids;
};

// A page's text before the first heading, and each heading with what follows it.
const splitSections = (body) => body.split(/(?=<h[23][\s>])/);
const closesItsTags = (html) => ["div", "details", "table", "ul", "ol"].every((t) => (html.match(new RegExp(`<${t}[\\s>]`, "g")) || []).length === (html.match(new RegExp(`</${t}>`, "g")) || []).length);

/**
 * A translation with the sections of the English page `en`: its own ones, and in
 * English those it does not have. `list` is the page's entry in translated.json.
 * Returns the body and how many sections are in English, or null when the
 * translation fits neither the list nor the English page.
 */
export function fitTranslation(body, en, list) {
  const [intro, ...own] = splitSections(body);
  const [, ...english] = splitSections(en.body);
  let from; // for each English section the index of the translated one, or -1
  if (list?.length === own.length) {
    // The id of a heading comes from its text until it is given another.
    from = english.map((s, i) => {
      const at = list.indexOf(en.ids[i]);
      return at >= 0 ? at : list.indexOf(slugify(s.match(/^<h([23])[^>]*>([\s\S]*?)<\/h\1>/)?.[2] ?? ""));
    });
  } else if (own.length === english.length) from = own.map((_, i) => i);
  else return null;
  if (from.every((at, i) => at === i) && own.length === english.length) return { body, missing: 0 };
  if (![...own, ...english].every(closesItsTags)) return null;
  let html = intro;
  from.forEach((at, i) => {
    if (at >= 0) html += own[at];
    else html += `${i && from[i - 1] < 0 ? "" : '<div lang="en">\n'}${english[i].trim()}\n${from[i + 1] < 0 ? "\n" : "</div>\n\n"}`;
  });
  return { body: html, missing: from.filter((at) => at < 0).length };
}

const ICON_SEARCH = `<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><path d="M21 21l-5.2-5.2M17 10.5a6.5 6.5 0 11-13 0 6.5 6.5 0 0113 0z" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="square"/></svg>`;
const ICON_LANG = `<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true"><path d="M12 21a9 9 0 100-18 9 9 0 000 18zM3.6 9h16.8M3.6 15h16.8M12 3c2.3 2.5 3.5 5.5 3.5 9s-1.2 6.5-3.5 9c-2.3-2.5-3.5-5.5-3.5-9s1.2-6.5 3.5-9z" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>`;

/**
 * Writes the docs into `out` and returns the sitemap entries, the pages for
 * llms.txt and any problems found (the build stops on them).
 */
export async function buildDocs({ root, out, siteUrl, repo, latest, socialImage }) {
  const DOCS = path.join(root, "content", "docs");
  const { sections } = await import(path.join(DOCS, "nav.mjs"));
  const EN = JSON.parse(readFileSync(path.join(DOCS, "i18n", "en.json"), "utf8"));
  const ISSUES = `${repo}/issues`;
  const NEW_ISSUE = `${repo}/issues/new/choose`;
  const problems = [];
  const sitemap = [];
  const images = new Set();

  // Dates from git: when a page was added and last changed.
  const git = (args) => {
    try {
      return execSync(`git ${args}`, { cwd: root, stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 28 }).toString().trim();
    } catch {
      return "";
    }
  };
  const today = new Date().toISOString().slice(0, 10);
  const dirty = new Set(git("status --porcelain --untracked-files=all -- content/docs").split("\n").filter(Boolean).map((l) => l.slice(3).replace(/^website\//, "")));
  // One look through the history for all pages: a git process for each of the
  // two thousand takes minutes.
  // Vercel gives the build only the last few commits, or none, and then every page
  // would seem to have changed today. So the history comes from GitHub there.
  let log = "";
  if (git("rev-parse --is-shallow-repository") === "false") log = git("log --no-renames --name-status --relative --format=%cs -- content/docs");
  else {
    const dir = mkdtempSync(path.join(tmpdir(), "notepadex-history-"));
    try {
      const run = (args) => execFileSync("git", args, { cwd: dir, stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 28, timeout: 180_000 }).toString();
      run(["init", "-q", "--bare"]);
      // commits and folders, without the files
      run(["fetch", "-q", "--filter=blob:none", `${repo}.git`, process.env.VERCEL_GIT_COMMIT_SHA || "HEAD"]);
      log = run(["log", "--no-renames", "--name-status", "--format=%cs", "FETCH_HEAD", "--", "website/content/docs"]).replaceAll("\twebsite/", "\t");
    } catch (e) {
      console.warn(`The docs have no dates, their history could not be read: ${e.message.split("\n")[0]}`);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
  const added = new Map();
  const changed = new Map();
  let day = "";
  for (const line of log.split("\n")) {
    const [kind, src] = line.split("\t");
    if (!src) {
      if (kind) day = kind;
      continue;
    }
    // the newest commit comes first
    if (!changed.has(src)) changed.set(src, day);
    if (kind === "A") added.set(src, day);
  }
  const modified = (src) => (dirty.has(src) ? today : changed.get(src));
  const published = (src) => added.get(src) ?? (dirty.has(src) ? today : undefined);

  // Content hashes of the stylesheet and the script, so they can be cached for good.
  const assets = {};
  for (const [kind, dir] of [["css", "css"], ["js", "js"]]) {
    let src = readFileSync(path.join(root, "static", dir, `docs.${kind}`), "utf8");
    // The brand's colours and type come first, as in site.css.
    if (kind === "css") src = readFileSync(path.join(root, "static", "css", "tokens.css"), "utf8") + "\n" + src;
    const hash = createHash("sha256").update(src).digest("hex").slice(0, 10);
    const name = `/${dir}/docs.${hash}.${kind}`;
    await mkdir(path.join(out, dir), { recursive: true });
    await writeFile(path.join(out, name), src);
    assets[kind] = name;
  }

  const STRUCT = [{ key: "index", rel: "/", file: "index.html" }];
  for (const s of sections) {
    STRUCT.push({ key: s.slug, rel: `/${s.slug}/`, file: `${s.slug}.html`, section: s.slug, isIndex: true });
    for (const p of s.pages) STRUCT.push({ key: `${s.slug}/${p}`, rel: `/${s.slug}/${p}/`, file: `${s.slug}/${p}.html`, section: s.slug });
  }
  const ENG = new Map(
    STRUCT.map((e) => {
      const pg = readPage(path.join(DOCS, "en", e.file));
      return [e.key, { ...pg, ids: headingIds(pg.body) }];
    }),
  );
  const TRANSLATED = JSON.parse(readFileSync(path.join(DOCS, "translated.json"), "utf8"));
  const inEnglish = new Map(); // page: how many of its sections the translations lack
  const RELS = new Set(STRUCT.map((e) => e.rel));
  const LIVE = LANGS.filter((l) => l.code === "en" || existsSync(path.join(DOCS, l.code)));
  const llms = [];

  for (const L of LIVE) {
    const T = { ...EN, ...(L.code === "en" ? {} : existsSync(path.join(DOCS, "i18n", `${L.code}.json`)) ? JSON.parse(readFileSync(path.join(DOCS, "i18n", `${L.code}.json`), "utf8")) : {}) };
    const OS = Object.fromEntries(OS_KEYS.map((k) => [k, T[`os_${k}`]]));
    // A page of the site in this language where it is translated (langs.mjs).
    const site = (u, name) => (L.code !== "en" && existsSync(path.join(root, "content", "i18n", L.code, "pages", `${name}.html`)) ? `${L.prefix}${u}` : u);

    // The title of such a page in this language.
    const legal = (name, english) => {
      const file = path.join(root, "content", "i18n", L.code, "pages", `${name}.html`);
      return (L.code !== "en" && existsSync(file) && readFileSync(file, "utf8").match(/^title: (.*)$/m)?.[1]) || english;
    };

    const pages = STRUCT.map((e) => {
      const en = ENG.get(e.key);
      const file = path.join(DOCS, L.code, e.file);
      let pg = en;
      let translated = L.code === "en";
      if (!translated && existsSync(file)) {
        const own = readPage(file);
        const fit = fitTranslation(own.body, en, TRANSLATED[e.key]);
        if (fit) {
          pg = { ...own, body: fit.body };
          translated = true;
          if (fit.missing) inEnglish.set(e.key, Math.max(fit.missing, inEnglish.get(e.key) || 0));
        } else console.warn(`content/docs/${L.code}/${e.file}: shown in English, its headings fit neither translated.json nor the English page`);
      }
      return {
        ...pg,
        new: en.new,
        key: e.key,
        rel: e.rel,
        path: L.base + e.rel,
        src: `content/docs/${translated ? L.code : "en"}/${e.file}`,
        enIds: en.ids,
        sectionSlug: e.section,
        isIndex: !!e.isIndex,
        isHome: e.key === "index",
        translated,
      };
    });
    const home = pages[0];
    const secs = sections.map((s) => {
      const items = pages.filter((p) => p.sectionSlug === s.slug);
      const sec = { slug: s.slug, index: items[0], items, title: items[0].nav || items[0].title };
      items.forEach((p) => (p.section = sec));
      return sec;
    });
    const flat = pages.slice(1);

    function transform(page) {
      let html = page.body
        .replaceAll("{{repo}}", repo)
        .replaceAll("{{issues}}", ISSUES)
        .replaceAll("{{newissue}}", NEW_ISSUE)
        .replaceAll("{{version}}", latest?.version ?? "");
      const toc = [];
      const used = new Set();
      let n = 0;
      const count = (html.match(/<h([23])(?:\s[^>]*)?>[\s\S]*?<\/h\1>/g) || []).length;
      html = html.replace(/<h([23])((?:\s[^>]*)?)>([\s\S]*?)<\/h\1>/g, (all, lvl, attrs, inner) => {
        let id = (attrs.match(/\sid="([^"]+)"/) || [])[1];
        if (!id) {
          id = (count === page.enIds.length && page.enIds[n]) || slugify(inner) || "section";
          let k = 2;
          const base = id;
          while (used.has(id)) id = `${base}-${k++}`;
          attrs += ` id="${id}"`;
        }
        n++;
        used.add(id);
        toc.push({ id, level: +lvl, text: strip(inner) });
        return `<h${lvl}${attrs}><a class="anchor" href="#${id}" aria-hidden="true" tabindex="-1">#</a>${inner}</h${lvl}>`;
      });
      let group = 0;
      html = html.replace(/<div class="os">([\s\S]*?)<\/div>\s*<!-- \/os -->/g, (all, inner) => {
        group++;
        const panels = [];
        inner.replace(/<div data-os="([^"]+)"(?: data-label="([^"]+)")?>([\s\S]*?)<\/div>\s*<!-- \/panel -->/g, (m, keys, label, body) => {
          const ks = keys.split(",").map((k) => k.trim());
          ks.forEach((k) => {
            if (!OS[k]) throw new Error(`${page.src}: unknown platform ${k}`);
          });
          panels.push({ ks, label: label || ks.map((k) => OS[k]).join(", "), body });
          return "";
        });
        if (!panels.length) throw new Error(`${page.src}: empty platform selector`);
        const id = `os${group}`;
        return `<div class="os-tabs" data-os-group>
<div class="os-tabs__bar" role="tablist" aria-label="${esc(T.platform)}">${panels.map((p, i) => `<button type="button" role="tab" id="${id}-t${i}" aria-controls="${id}-p${i}" aria-selected="${i === 0}" data-os="${p.ks.join(" ")}">${esc(p.label)}</button>`).join("")}</div>
${panels.map((p, i) => `<div class="os-tabs__panel" role="tabpanel" id="${id}-p${i}" aria-labelledby="${id}-t${i}" data-os="${p.ks.join(" ")}"><p class="os-tabs__label">${esc(p.label)}</p>\n${p.body.trim()}\n</div>`).join("\n")}
</div>`;
      });
      if (html.includes('<div class="os">') || html.includes("<!-- /panel -->")) throw new Error(`${page.src}: a platform selector was not closed with <!-- /os --> and <!-- /panel -->`);
      html = html.replace(/<img\s([^>]*?)\/?>/g, (all, attrs) => {
        const src = (attrs.match(/src="([^"]+)"/) || [])[1];
        if (!src || !src.startsWith("/")) return all;
        const file = path.join(root, "static", src);
        if (!existsSync(file)) throw new Error(`${page.src}: missing image ${src}`);
        if (!/\salt="[^"]+"/.test(" " + attrs)) throw new Error(`${page.src}: image without alt: ${src}`);
        images.add(src);
        const [w, h] = imageSize(file);
        let a = attrs.trim();
        if (!/width=/.test(a)) a += ` width="${w}" height="${h}"`;
        if (!/loading=/.test(a)) a += ` loading="lazy" decoding="async"`;
        return `<img ${a}>`;
      });
      html = html.replace(/href="\/docs(\/[^"#]*)?(#[^"]*)?"/g, (m, rel = "/", hash = "") => {
        if (!RELS.has(rel)) problems.push(`${page.src}: link to a missing page /docs${rel}`);
        return `href="${L.base}${rel}${hash}"`;
      });
      const faq = [];
      html.replace(/<details class="faq">\s*<summary>([\s\S]*?)<\/summary>([\s\S]*?)<\/details>/g, (m, q, a) => {
        faq.push([strip(q), strip(a)]);
        return m;
      });
      const howto = [];
      html.replace(/<ol class="steps" data-howto="([^"]+)">([\s\S]*?)<\/ol>/g, (m, name, items) => {
        const steps = [...items.matchAll(/<li>([\s\S]*?)<\/li>/g)].map((x) => strip(x[1]));
        howto.push({ name, steps });
        return m;
      });
      html = html.replace(/ data-howto="[^"]+"/g, "");
      return { html, toc, faq, howto };
    }

    const alternates = (page) => {
      const e = STRUCT.find((x) => x.key === page.key);
      const have = LIVE.filter((l) => l.code === "en" || existsSync(path.join(DOCS, l.code, e.file)));
      if (have.length < 2) return "";
      return have.map((l) => `<link rel="alternate" hreflang="${l.code}" href="${siteUrl}${l.base}${e.rel}">`).join("\n") + `\n<link rel="alternate" hreflang="x-default" href="${siteUrl}/docs${e.rel}">\n`;
    };
    const langMenu = (page, where) =>
      LIVE.length < 2
        ? ""
        : `<details class="lang lang--${where}"><summary aria-label="${esc(T.language)}">${ICON_LANG}<span>${esc(L.name)}</span></summary><div class="lang__menu"><p class="lang__title">${esc(T.language)}</p><ul>${LIVE.map((l) => `<li><a href="${l.base}${page.rel}" hreflang="${l.code}" lang="${l.code}"${l === L ? ' aria-current="true"' : ""}>${esc(l.name)}</a></li>`).join("")}</ul></div></details>`;

    function head(page, { title, desc, ld }) {
      const url = siteUrl + page.path;
      const robots = page.translated ? "index, follow, max-image-preview:large, max-snippet:-1" : "noindex, follow";
      const shot = page.image ? `${siteUrl}${page.image}` : `${siteUrl}${socialImage.path}`;
      return `<!doctype html>
<html lang="${L.code}" data-theme="night" data-docs="${L.base}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)}</title>
<meta name="description" content="${esc(desc)}">
<meta name="robots" content="${robots}">
<link rel="canonical" href="${url}">
${alternates(page)}<meta property="og:site_name" content="NotepadEX">
<meta property="og:locale" content="${L.locale}">
<meta property="og:type" content="article">
<meta property="og:title" content="${esc(title)}">
<meta property="og:description" content="${esc(desc)}">
<meta property="og:url" content="${url}">
<meta property="og:image" content="${shot}">
<meta property="og:image:alt" content="${esc(page.image ? page.title : socialImage.alt)}">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="${esc(title)}">
<meta name="twitter:description" content="${esc(desc)}">
<meta name="twitter:image" content="${shot}">
<meta name="color-scheme" content="dark light">
<meta name="theme-color" content="#0d0d12">
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/logo/mark-small.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="alternate" type="application/rss+xml" title="NotepadEX news and releases" href="/index.xml">
<link rel="preload" href="/fonts/jetbrains-mono-latin-800-normal.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${assets.css}">
<script>
try { var t = localStorage.getItem("theme"); if (t === "day" || t === "night") document.documentElement.dataset.theme = t; var o = localStorage.getItem("notepadex-docs-os"); if (o) document.documentElement.dataset.os = o; } catch (e) {}
</script>
${ld.map(ldTag).join("\n")}
</head>
<body>
<a class="skip" href="#content">${esc(T.skip)}</a>
`;
    }

    const topbar = (page, cur) => `<header class="top">
  <div class="top__in">
    <a class="lockup" href="${site("/", "index")}" aria-label="NotepadEX home">
      <img class="logo-night" src="/logo/lockup-on-dark.svg" alt="NotepadEX" width="146" height="32">
      <img class="logo-day" src="/logo/lockup-on-light.svg" alt="" width="146" height="32">
    </a>
    <a class="top__docs" href="${L.base}/">${esc(T.docs)}</a>
    <button type="button" class="search-btn" data-search-open aria-label="${esc(T.searchLabel)}">${ICON_SEARCH}<span>${esc(T.searchButton)}</span><kbd>Ctrl K</kbd></button>
    <nav class="top__nav" aria-label="${esc(T.site)}">
      <a href="/app/">${esc(T.webApp)}</a>
      <a href="${site("/compare/", "compare")}">${esc(T.compare)}</a>
      <a href="${repo}">GitHub</a>
      ${langMenu(page, "top")}
      <button type="button" class="theme-toggle" data-theme-toggle aria-label="${esc(T.theme)}"><span class="theme-toggle__night">${esc(T.night)}</span><span class="theme-toggle__day">${esc(T.day)}</span></button>
      <a class="btn" href="${site("/downloads/", "downloads")}">${esc(T.download)}</a>
    </nav>
    <button type="button" class="nav-btn" aria-expanded="false" aria-controls="docs-nav" aria-label="${esc(T.menu)}"><span></span><span></span><span></span></button>
  </div>
  <nav class="tabs" aria-label="${esc(T.sections)}">
    <div class="tabs__in">
      <a href="${L.base}/"${page.isHome ? ' aria-current="true"' : ""}>${esc(T.docsHomeShort)}</a>
      ${secs.map((s) => `<a href="${s.index.path}"${cur === s ? ' aria-current="true"' : ""}>${esc(s.title)}</a>`).join("\n      ")}
    </div>
  </nav>
</header>`;

    const searchDialog = `<div class="search" id="search" hidden>
  <template id="search-none"><div class="search__empty"><p>${fill(T.searchNone, { issues: NEW_ISSUE })}</p></div></template>
  <div class="search__backdrop" data-search-close></div>
  <div class="search__panel" role="dialog" aria-modal="true" aria-label="${esc(T.searchLabel)}">
    <div class="search__field">${ICON_SEARCH}<input id="search-input" type="search" placeholder="${esc(T.searchPlaceholder)}" autocomplete="off" spellcheck="false" aria-controls="search-results" aria-label="${esc(T.searchLabel)}"><kbd>Esc</kbd></div>
    <div class="search__results" id="search-results" role="listbox">
      <div class="search__empty">
        <p>${esc(T.searchHint)}</p>
        <div class="search__quick">${secs.map((s) => `<a href="${s.index.path}">${esc(s.title)}</a>`).join("")}</div>
      </div>
    </div>
  </div>
</div>`;

    const footer = (page) => `<footer class="foot">
  <div class="foot__in">
    <p>${fill(esc(T.license), { gpl: `<a href="${repo}/blob/main/LICENSE">GPL-3.0</a>` })}</p>
    <nav aria-label="${esc(T.footer)}">
      <a href="${L.base}/">${esc(T.docs)}</a>
      <a href="${L.base}/help/get-help/">${esc(T.getHelp)}</a>
      <a href="${NEW_ISSUE}">${esc(T.feedback)}</a>
      <a href="${repo}/releases">${esc(T.releases)}</a>
      <a href="${site("/news/", "news")}">${esc(T.news)}</a>
      <a href="${site("/compare/", "compare")}">${esc(T.compare)}</a>
      <a href="${repo}">GitHub</a>
      <a href="${site("/privacy/", "privacy")}">${esc(legal("privacy", "Privacy policy"))}</a>
      <a href="${site("/terms/", "terms")}">${esc(legal("terms", "Terms of service"))}</a>
    </nav>
    ${langMenu(page, "foot")}
  </div>
</footer>
<script src="${assets.js}" defer></script>
</body>
</html>
`;

    const badge = (p) => (p.new ? `<span class="badge-new">${esc(fill(T.newIn, { v: p.new }))}</span>` : "");
    // The sidebar lists only the pages of the section chosen in the tabs
    // above it (the docs home shows the first section's), so it never
    // repeats the tabs.
    const sidebar = (page) => {
      const s = page.section || secs[0];
      return [
        `<a class="side__title" href="${s.index.path}">${esc(s.title)}</a>`,
        `<ul class="side__list">${s.items
          .map((p) => `<li><a href="${p.path}"${p === page ? ' aria-current="page"' : ""}>${esc(p.isIndex ? T.overview : p.nav || p.title)}${p.new ? ` <span class="dot-new">${esc(T.newDot)}</span>` : ""}</a></li>`)
          .join("")}</ul>`,
      ].join("\n");
    };

    const index = [];
    for (const page of pages) {
      const { html, toc, faq, howto } = transform(page);
      const s = page.section;
      const i = flat.indexOf(page);
      const prev = page.isHome ? null : i > 0 ? flat[i - 1] : home;
      const next = page.isHome ? flat[0] : flat[i + 1];
      const title = page.isHome ? page.seo || page.title : `${page.seo || page.title} | ${T.titleSuffix}`;
      const crumbs = [["NotepadEX", "/"], [T.docs, `${L.base}/`]];
      if (s && !page.isIndex) crumbs.push([s.title, s.index.path]);
      if (!page.isHome) crumbs.push([page.nav || page.title, page.path]);
      const url = siteUrl + page.path;
      const ld = [
        {
          "@context": "https://schema.org",
          "@type": page.isHome || page.isIndex ? "CollectionPage" : "TechArticle",
          "@id": `${url}#page`,
          url,
          name: page.title,
          headline: page.title,
          description: page.description,
          inLanguage: page.translated ? L.code : "en",
          datePublished: published(page.src),
          dateModified: modified(page.src),
          image: page.image ? `${siteUrl}${page.image}` : `${siteUrl}${socialImage.path}`,
          isPartOf: { "@type": "WebSite", "@id": `${siteUrl}/#website`, name: "NotepadEX", url: `${siteUrl}/` },
          about: {
            "@type": "SoftwareApplication",
            "@id": `${siteUrl}/#software`,
            name: "NotepadEX",
            applicationCategory: "DeveloperApplication",
            operatingSystem: "Windows, macOS, Linux, Web",
            url: `${siteUrl}/`,
            ...(latest ? { softwareVersion: latest.version } : {}),
          },
          publisher: { "@type": "Organization", "@id": `${siteUrl}/#project`, name: "NotepadEX", url: `${siteUrl}/`, logo: `${siteUrl}/logo/icon-512.png` },
          ...(page.isHome || page.isIndex ? {} : { author: { "@type": "Organization", "@id": `${siteUrl}/#project`, name: "NotepadEX" }, proficiencyLevel: "Beginner" }),
          ...(L.code !== "en" && page.translated ? { translationOfWork: { "@id": `${siteUrl}/docs${page.rel}#page` } } : {}),
        },
        {
          "@context": "https://schema.org",
          "@type": "BreadcrumbList",
          itemListElement: crumbs.map(([name, p], k) => ({ "@type": "ListItem", position: k + 1, name, item: siteUrl + p })),
        },
      ];
      if (page.isHome) {
        ld.push({
          "@context": "https://schema.org",
          "@type": "WebSite",
          "@id": `${siteUrl}${L.base}/#search`,
          url: `${siteUrl}${L.base}/`,
          name: `NotepadEX ${T.docs}`,
          inLanguage: L.code,
          potentialAction: { "@type": "SearchAction", target: { "@type": "EntryPoint", urlTemplate: `${siteUrl}${L.base}/?q={search_term_string}` }, "query-input": "required name=search_term_string" },
        });
      }
      if (faq.length) ld.push({ "@context": "https://schema.org", "@type": "FAQPage", mainEntity: faq.map(([q, a]) => ({ "@type": "Question", name: q, acceptedAnswer: { "@type": "Answer", text: a } })) });
      for (const h of howto) ld.push({ "@context": "https://schema.org", "@type": "HowTo", name: h.name, step: h.steps.map((t, k) => ({ "@type": "HowToStep", position: k + 1, text: t })) });
      // The section's pages, except those the overview has cards for itself.
      const rest = page.isIndex ? s.items.slice(1).filter((p) => !html.includes(`<a class="card" href="${p.path}"`)) : [];
      const cards = rest.length
        ? `<div class="cards">${rest
            .map((p) => `<a class="card" href="${p.path}"><b>${esc(p.title)}${badge(p)}</b><span>${esc(p.description)}</span></a>`)
            .join("")}</div>`
        : "";
      const doc =
        head(page, { title, desc: page.description, ld }) +
        topbar(page, s) +
        `
<div class="docs">
  <aside class="side" id="docs-nav" aria-label="${esc(T.docs)}">
    <nav>
${sidebar(page)}
    </nav>
  </aside>
  <main class="content" id="content">
    <article${page.translated ? "" : ' lang="en"'}>
      <nav class="crumbs" aria-label="${esc(T.breadcrumb)}"><ol>${crumbs.map(([nm, p], k) => (k === crumbs.length - 1 ? `<li><span aria-current="page">${esc(nm)}</span></li>` : `<li><a href="${p}">${esc(nm)}</a></li>`)).join("")}</ol></nav>
      ${page.translated ? "" : `<div class="callout warn" lang="${L.code}"><p>${esc(T.notTranslated)}</p></div>`}
      <header class="doc-head">
        ${s ? `<p class="doc-head__sec">${esc(s.title)}</p>` : ""}
        <h1>${esc(page.title)}</h1>${badge(page)}
        <p class="lede">${esc(page.description)}</p>
      </header>
      <div class="prose">
${html.trim()}
${cards}
      </div>
      <div class="doc-meta">
        ${modified(page.src) ? `<span>${esc(fill(T.updated, { date: modified(page.src) }))}</span>` : ""}
        <a href="${repo}/blob/develop/website/${page.src}">${esc(T.edit)}</a>
        <a href="${NEW_ISSUE}">${esc(T.wrong)}</a>
      </div>
      <nav class="pager" aria-label="${esc(T.pager)}">
        ${prev ? `<a class="pager__prev" href="${prev.path}" rel="prev"><span>${esc(T.previous)}</span><b>${esc(prev.nav || prev.title)}</b></a>` : "<span></span>"}
        ${next ? `<a class="pager__next" href="${next.path}" rel="next"><span>${esc(T.next)}</span><b>${esc(next.nav || next.title)}</b></a>` : "<span></span>"}
      </nav>
    </article>
  </main>
  <aside class="toc" aria-label="${esc(T.onThisPage)}">
    ${
      toc.length
        ? `<p class="toc__title">${esc(T.onThisPage)}</p>
    <nav><ul>${toc.map((t) => `<li class="l${t.level}"><a href="#${t.id}">${esc(t.text)}</a></li>`).join("")}</ul></nav>`
        : ""
    }
  </aside>
</div>
${searchDialog}
${footer(page)}`;

      const file = path.join(out, page.path, "index.html");
      await mkdir(path.dirname(file), { recursive: true });
      await writeFile(file, withPolicy(doc));

      if (L.code === "en") {
        if (title.length > 65) problems.push(`${page.path}: title is ${title.length} characters, keep it to 65 (set "seo:")`);
        if (page.description.length < 70 || page.description.length > 160) problems.push(`${page.path}: description is ${page.description.length} characters, keep it between 70 and 160`);
        llms.push({ title: page.title, url: page.path, summary: page.description, section: s?.title });
      }
      if (!page.translated) continue;
      sitemap.push({ url: page.path, lastmod: modified(page.src) });
      index.push({
        t: page.title,
        u: page.path,
        s: s ? s.title : T.docs,
        d: page.description,
        h: toc.map((t) => [t.text, t.id]),
        x: strip(html.replace(/<p class="os-tabs__label">[\s\S]*?<\/p>/g, "").replace(/<a class="anchor"[^>]*>#<\/a>/g, "")).slice(0, 8000),
      });
    }
    await writeFile(path.join(out, L.base.slice(1), "search-index.json"), JSON.stringify(index));
  }
  if (inEnglish.size) console.log(`Docs sections not translated yet, shown in English: ${[...inEnglish].map(([key, n]) => `${key} (${n})`).join(", ")}`);
  return { sitemap, problems, llms, images: images.size, languages: LIVE.length };
}
