// Counts crashes of NotepadEX: www.notepadex.com/api/crash/.
//
// The desktop program sends one only when its user presses "Count This Crash"
// in ? > Crash Reports: the version, the system and the failing function, as
// shown there (crates/notepadex/src/crash/count.rs). Nothing else is kept, not
// even the address it came from.
//
// Each count is a small file of the private Blob store "notepadex-crash-counts",
// whose name says all: crashes/<version>/<system>/<function>/<random>.
//
// A GET shows the counts, but only at the project's own *.vercel.app address,
// where Vercel lets in nobody but the members of the team. See website/README.md.

import { list, put } from "@vercel/blob";

const MOST = 1000; // characters of a request
const VERSION = /^\d{1,4}\.\d{1,4}\.\d{1,4}(-[0-9A-Za-z.]{1,20})?$/;
const SYSTEM = /^(windows|macos|linux|freebsd) (x86_64|aarch64)$/;
const FUNCTION = /^[\w:<>&,.()[\]{}#*+$'~ /=-]{1,200}$/;

// Of one instance of this function. A program that sends over and over is
// not to use up what the store may take in a month.
const PER_MINUTE = 20;
let minute = 0;
let taken = 0;

const text = (status, body) => new Response(`${body}\n`, { status, headers: { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" } });
const html = (s) => s.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);

/** The name of the file for this crash without its random end, or null. */
export function nameOf(crash) {
  const { version, system, function: name } = crash ?? {};
  const good = [[version, VERSION], [system, SYSTEM], [name, FUNCTION]].every(([s, re]) => typeof s === "string" && re.test(s));
  return good ? `crashes/${version}/${system.replace(" ", "-")}/${Buffer.from(name).toString("base64url")}/` : null;
}

/** The counts of these files, the newest version and the most frequent first. */
export function countsOf(files) {
  const counts = new Map();
  for (const { pathname, uploadedAt } of files) {
    const [, version, system, name] = pathname.split("/");
    if (!name) continue;
    const key = [version, system, name].join("/");
    const last = new Date(uploadedAt).toISOString().slice(0, 10);
    const c = counts.get(key) ?? { version, system, name: Buffer.from(name, "base64url").toString(), count: 0, last };
    c.count += 1;
    if (last > c.last) c.last = last;
    counts.set(key, c);
  }
  return [...counts.values()].sort((a, b) => b.version.localeCompare(a.version, "en", { numeric: true }) || b.count - a.count);
}

export async function POST(request) {
  const body = await request.text();
  let name = null;
  try {
    if (body.length <= MOST) name = nameOf(JSON.parse(body));
  } catch {
    // no JSON
  }
  if (!name) return text(400, "This is not a crash of NotepadEX.");
  const now = Math.floor(Date.now() / 60_000);
  if (now !== minute) [minute, taken] = [now, 0];
  if (taken >= PER_MINUTE) return text(429, "Too many at once. Try again in a minute.");
  taken += 1;
  await put(`${name}${crypto.randomUUID()}`, "1", { access: "private", contentType: "text/plain" });
  return text(200, "Counted. Thank you.");
}

export async function GET(request) {
  const host = request.headers.get("host") ?? "";
  if (!host.endsWith(".vercel.app")) return text(404, "Not found.");
  const files = [];
  let cursor;
  do {
    const page = await list({ prefix: "crashes/", cursor });
    files.push(...page.blobs);
    cursor = page.hasMore ? page.cursor : undefined;
  } while (cursor);
  const rows = countsOf(files).map((c) => `<tr><td>${html(c.version)}<td>${html(c.system)}<td><code>${html(c.name)}</code><td>${c.count}<td>${c.last}`);
  const page = `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="robots" content="noindex"><title>Crashes of NotepadEX</title>
<style>body{font:15px system-ui;margin:2em}td,th{text-align:left;padding:.3em 1em .3em 0;border-bottom:1px solid #ccc}</style>
<h1>Crashes of NotepadEX</h1><p>${files.length} counted by people who pressed "Count This Crash".</p>
<table><tr><th>Version<th>System<th>Function<th>Count<th>Last${rows.join("\n")}</table></html>`;
  return new Response(page, { headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" } });
}
