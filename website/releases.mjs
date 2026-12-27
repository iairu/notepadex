// The releases published on GitHub, so that the website always offers the
// newest one without a hand-written page for each version.
//
// fetchReleases() asks the GitHub API for the published releases, with their
// files and notes. When the API cannot be reached or refuses (it allows 60
// requests an hour without a token; set GITHUB_TOKEN to raise that), it falls
// back to the releases Atom feed, which has no limit but does not list the
// files. Without either, the site is built from content/downloads/ alone.
// NOTEPADEX_OFFLINE=1 skips the network.

import { stripTags } from "./html.mjs";

const API = "https://api.github.com/repos/iairu/notepadex/releases?per_page=100";
const FEED = "https://github.com/iairu/notepadex/releases.atom";

// Up to 0.6.7 the names of the Windows packages did not say "windows".
const windows = (v, ext) => `NotepadEX-${v}-${older("0.6.7", v) ? "windows-" : ""}x64.${ext}`;

// Every package a release can have, in the order the download table lists them.
export const PACKAGES = [
  { key: "windows-msi", file: (v) => windows(v, "msi"), platform: "Windows x64", label: "Installer (.msi)", button: "Windows installer (.msi)", how: "Run the installer. It is not code-signed yet, so SmartScreen may warn once: choose More info, then Run anyway." },
  { key: "windows-zip", file: (v) => windows(v, "zip"), platform: "Windows x64, portable", label: "Portable (.zip)", how: "Unzip anywhere and run <code>notepadex.exe</code>." },
  { key: "macos-dmg", file: (v) => `NotepadEX-${v}-macos-universal.dmg`, platform: "macOS (Apple silicon and Intel)", label: "Disk image (.dmg)", button: "macOS (.dmg)", how: "Drag NotepadEX to Applications. It is not notarized, so the first time right-click it and choose Open." },
  { key: "macos-zip", file: (v) => `NotepadEX-${v}-macos-universal.zip`, platform: "macOS (Apple silicon and Intel)", label: "App (.zip)", how: "Unzip and drag NotepadEX to Applications. The first time, right-click it and choose Open." },
  { key: "linux-deb", file: (v) => `notepadex_${v}_amd64.deb`, platform: "Linux x64 (Debian, Ubuntu)", label: "Package (.deb)", button: "Linux (.deb)", how: (v) => `<code>sudo apt install ./notepadex_${v}_amd64.deb</code>` },
  { key: "linux-tar", file: (v) => `NotepadEX-${v}-linux-x64.tar.gz`, platform: "Linux x64, portable", label: "Portable (.tar.gz)", how: "Unpack and run <code>./notepadex</code>, or <code>packaging/linux/install.sh</code> to add it to the menu. Needs GTK 3." },
  { key: "linux-appimage", since: "0.6.6", file: (v) => `NotepadEX-${v}-linux-x64.AppImage`, platform: "Linux x64, any distribution", label: "AppImage", how: "Make it executable (<code>chmod +x</code>) and run it: nothing to unpack. Needs FUSE, which most desktops have." },
  { key: "web-zip", file: (v) => `NotepadEX-${v}-web.zip`, platform: "Web", label: "Web app (.zip)", how: `The web app as static files, to host yourself. Or just <a href="/app/">open it here</a>.` },
];

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

async function get(url, accept, token = process.env.GITHUB_TOKEN) {
  const headers = { Accept: accept, "User-Agent": "notepadex-website-build" };
  if (token && url.startsWith("https://api.github.com/")) headers.Authorization = `Bearer ${token}`;
  const res = await fetch(url, { headers, signal: AbortSignal.timeout(20000) });
  // A token that does not work for this repository: ask again without it.
  if (res.status === 401 && headers.Authorization) return get(url, accept, "");
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  return res;
}

const fromXml = (s) => s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&amp;/g, "&");

// Returns [{ version, date, assets: Set | null, notesHtml }], newest first.
// assets is null when the files are not known (the feed fallback).
export async function fetchReleases() {
  if (process.env.NOTEPADEX_OFFLINE) return [];
  try {
    const list = await (await get(API, "application/vnd.github+json")).json();
    return list
      .filter((r) => !r.draft && /^v\d/.test(r.tag_name))
      .map((r) => ({
        version: r.tag_name.slice(1),
        date: (r.published_at ?? r.created_at).slice(0, 10),
        assets: new Set(r.assets.map((a) => a.name)),
        notesHtml: notesToHtml(r.body ?? ""),
      }));
  } catch (e) {
    console.warn(`releases: GitHub API failed (${e.message}); trying the releases feed`);
  }
  try {
    const xml = await (await get(FEED, "application/atom+xml")).text();
    return [...xml.matchAll(/<entry>([\s\S]*?)<\/entry>/g)]
      .map(([, e]) => ({
        tag: (e.match(/\/releases\/tag\/([^"<]+)/) ?? [])[1],
        date: ((e.match(/<updated>([^<]+)<\/updated>/) ?? [])[1] ?? "").slice(0, 10),
        content: fromXml((e.match(/<content type="html">([\s\S]*?)<\/content>/) ?? [])[1] ?? ""),
      }))
      .filter((r) => r.tag && /^v\d/.test(r.tag) && r.date)
      .map((r) => ({ version: r.tag.slice(1), date: r.date, assets: null, notesHtml: cleanFeedHtml(r.content) }));
  } catch (e) {
    console.warn(`releases: the releases feed failed too (${e.message}); building from content/downloads/ only`);
    return [];
  }
}

// The notes of a release: a summary with headings
// (.github/release-notes/README.md),
// or, until it is written, GitHub's "* Title by @user in https://.../pull/12"
// lines. Both end with the thank you to the contributors
// (.github/scripts/release-notes.sh) and "**Full Changelog**: https://...".
const REPO = "https://github.com/iairu/notepadex";
const NO_HEADING = /^(What's Changed|New Contributors)$/;
// The links to the packages that release-downloads.mjs puts into the notes. The
// website leaves them out: its pages have a table of their own.
export const DOWNLOADS = /\s*<!-- downloads\b[^>]*-->[\s\S]*?<!-- \/downloads -->\s*/;

// Text with its #12, @name and [name](https://github.com/...) as links.
const inline = (s) =>
  esc(s).replace(/\[([^\]]+)\]\((https:\/\/github\.com\/[^)\s]+)\)|(?<![\w/&])#(\d+)\b|(?<![\w/])@([\w-]+)/g, (all, name, url, issue, user) =>
    `<a href="${url ?? (issue ? `${REPO}/issues/${issue}` : `https://github.com/${user}`)}">${name ?? all}</a>`);

export function notesToHtml(md) {
  const out = [];
  let items = [];
  const endList = () => {
    if (items.length) out.push(`<ul>\n  ${items.join("\n  ")}\n</ul>`);
    items = [];
  };
  for (const raw of md.replace(DOWNLOADS, "\n\n").split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    const item = line.match(/^[*-]\s+(.*)$/);
    if (item) {
      // The first pull request of somebody is in the list above already.
      if (/^@\S+ made their first contribution in /.test(item[1])) continue;
      const pr = item[1].match(/\s+in\s+(https:\/\/github\.com\/[^\s]+\/pull\/(\d+))\s*$/);
      const t = item[1].replace(/\s+in\s+https:\/\/\S+\s*$/, "").replace(/\s+by\s+@[\w-]+(\[bot\])?\s*$/, "");
      items.push(`<li>${inline(t)}${pr ? ` (<a href="${esc(pr[1])}">#${pr[2]}</a>)` : ""}</li>`);
      continue;
    }
    endList();
    const heading = line.match(/^#{1,6}\s+(.*)$/);
    const full = line.match(/^\*\*Full Changelog\*\*:\s*(https:\/\/\S+)/);
    if (heading) {
      if (!NO_HEADING.test(heading[1])) out.push(`<h3>${esc(heading[1])}</h3>`);
    } else if (full) out.push(`<p><a href="${esc(full[1])}">Every change since the previous release</a></p>`);
    else out.push(`<p>${inline(line)}</p>`);
  }
  endList();
  return out.length ? `${out.join("\n")}\n` : "";
}

// The feed has the notes already as HTML: keep the headings, the lists without
// the mentions, and the paragraphs, all as plain text.
function cleanFeedHtml(html) {
  const text = (s) => stripTags(s).trim();
  let out = "";
  // without the links to the packages (DOWNLOADS; the feed has no comments)
  html = html.replace(/<h2\b[^>]*>\s*Downloads\s*<\/h2>[\s\S]*?(?=<h[1-6]\b|$)/, "");
  for (const [, tag, inner] of html.matchAll(/<(h[1-6]|li|p)\b[^>]*>([\s\S]*?)<\/\1>/g)) {
    if (tag === "li") {
      if (/made their first contribution in/.test(inner)) continue;
      const pr = inner.match(/\s+in\s+<a[^>]*href="(https:\/\/github\.com\/[^"]+\/pull\/(\d+))"/);
      const t = text(inner.replace(/\s+in\s+<a[\s\S]*$/, "").replace(/\s+by\s+<a[\s\S]*?<\/a>\s*$/, ""));
      out += `<li>${t}${pr ? ` (<a href="${esc(pr[1])}">#${pr[2]}</a>)` : ""}</li>\n`;
    } else if (tag === "p") {
      if (!/Full Changelog/.test(inner)) out += `<p>${text(inner)}</p>\n`;
    } else if (!NO_HEADING.test(text(inner))) out += `<h3>${text(inner)}</h3>\n`;
  }
  return out.replace(/(?:<li>.*<\/li>\n)+/g, (list) => `<ul>\n${list}</ul>\n`);
}

const older = (a, b) => a.localeCompare(b, "en", { numeric: true }) < 0;

// The versions that are out but not offered yet: the macOS packages come some
// time after the others (macos.yml), and until they are there the website keeps
// offering the release before. Older releases without them stay as they are.
export async function waitingForMac(releases) {
  const names = (v) => PACKAGES.filter((p) => p.key.startsWith("macos-")).map((p) => p.file(v));
  const waiting = new Set();
  for (const r of [...releases].sort((a, b) => (older(a.version, b.version) ? 1 : -1))) {
    const there = await Promise.all(names(r.version).map((n) => (r.assets ? r.assets.has(n) : exists(`${REPO}/releases/download/v${r.version}/${n}`))));
    if (there.every(Boolean)) return waiting;
    waiting.add(r.version);
  }
  // no release has them
  return new Set();
}

// For the feed fallback, which does not list the files. No answer counts as no.
async function exists(url) {
  try {
    return (await fetch(url, { method: "HEAD", signal: AbortSignal.timeout(20000) })).ok;
  } catch {
    return false;
  }
}

// The packages a release has. Unknown files (feed fallback): all that were
// made at its time (`since`: the first version with that package).
export const packagesOf = (r) => PACKAGES.filter((p) => (r.assets ? r.assets.has(p.file(r.version)) : !p.since || !older(r.version, p.since)));

export function downloadTable(repo, r) {
  const v = r.version;
  const url = (name) => `${repo}/releases/download/v${v}/${name}`;
  const has = (name) => !r.assets || r.assets.has(name);
  const rows = [];
  for (const p of packagesOf(r)) {
    const name = p.file(v);
    const cell = `<a href="${url(name)}">${p.label}</a>${has(`${name}.sha256`) ? ` · <a href="${url(`${name}.sha256`)}">SHA-256</a>` : ""}`;
    const how = typeof p.how === "function" ? p.how(v) : p.how;
    const last = rows[rows.length - 1];
    if (last && last.platform === p.platform) last.cells.push(cell);
    else rows.push({ platform: p.platform, cells: [cell], how });
  }
  return `<div class="table-wrap">
<table>
  <thead><tr><th>Platform</th><th>File</th><th>How to install</th></tr></thead>
  <tbody>
${rows.map((row) => `    <tr><td>${row.platform}</td><td>${row.cells.join("<br>")}</td><td>${row.how}</td></tr>`).join("\n")}
  </tbody>
</table>
</div>`;
}

// The page of a release that has no hand-written content/downloads/ file.
export function generatedPage(repo, r) {
  const platforms = [...new Set(packagesOf(r).map((p) => p.platform.split(/[ ,(]/)[0]))];
  const list = platforms.length > 1 ? `${platforms.slice(0, -1).join(", ")} and ${platforms.at(-1)}` : platforms[0] ?? "";
  return {
    name: `v${r.version}`,
    title: `Download NotepadEX v${r.version}`,
    date: r.date,
    summary: `Download NotepadEX ${r.version}${list ? ` for ${list.replace(/Web$/, "the web")}` : ""}: packages, SHA-256 digests and the list of changes in this release.`,
    body: `<h2 class="heading">Download</h2>
${downloadTable(repo, r)}

<h2 class="heading">Download source code</h2>
<p><a href="${repo}/releases/tag/v${r.version}">Release v${r.version} on GitHub</a>, with the source code as zip and tar.gz.</p>

<h2 class="heading">New features and bug fixes</h2>
${r.notesHtml || `<p>See the <a href="${repo}/releases/tag/v${r.version}">release on GitHub</a>.</p>`}
<h2 class="heading">Known limitations</h2>
<ul>
  <li>The Windows installer and executables are not code-signed, and the macOS app is not notarized.</li>
  <li>Windows ARM64 and 32-bit builds are not available yet.</li>
</ul>`,
  };
}
