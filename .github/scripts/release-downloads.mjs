#!/usr/bin/env node
// Puts links to the packages at the top of the notes of releases: the list of
// files below the notes is long with checksums, signatures and small updates.
//
//   node .github/scripts/release-downloads.mjs v0.6.14   that release
//   node .github/scripts/release-downloads.mjs           the newest release,
//     and those of the last ten that have the links already (the macOS
//     packages of a release can come after the next release)
//
// The links stand between two comments, so that they can be made again when a
// package was added. The rest of the notes stays as it is. Needs gh with a
// GH_TOKEN that may write contents, and GITHUB_REPOSITORY. DRY_RUN=1 prints
// the notes instead of changing them.
import { execFileSync } from "node:child_process";
import { DOWNLOADS, PACKAGES } from "../../website/releases.mjs";

const repo = process.env.GITHUB_REPOSITORY ?? "iairu/notepadex";
const gh = (args, input) => execFileSync("gh", ["api", ...args], { input, encoding: "utf8", maxBuffer: 1 << 28 });

// One row for each system, the usual package first.
const ROWS = [
  ["Windows", [["windows-msi", "Installer (.msi)"], ["windows-zip", "Portable (.zip)"]]],
  ["macOS (Apple silicon and Intel)", [["macos-dmg", "Disk image (.dmg)"], ["macos-zip", "App (.zip)"]]],
  ["Linux x64", [["linux-deb", "Debian and Ubuntu (.deb)"], ["linux-appimage", "AppImage"], ["linux-tar", "Portable (.tar.gz)"]]],
  ["Web", [["web-zip", "To host yourself (.zip)"]]],
];

function section(release) {
  const version = release.tag_name.slice(1);
  const have = new Set(release.assets.map((a) => a.name));
  // macos.yml takes hours. After a day the packages do not come any more.
  const fresh = Date.now() - Date.parse(release.published_at) < 24 * 3600 * 1000;
  const rows = [];
  for (const [system, packages] of ROWS) {
    const links = packages
      .map(([key, label]) => [PACKAGES.find((p) => p.key === key).file(version), label])
      .filter(([name]) => have.has(name))
      .map(([name, label]) => `[${label}](https://github.com/${repo}/releases/download/${release.tag_name}/${name})`);
    if (links.length) rows.push(`| ${system} | ${[`**${links[0]}**`, ...links.slice(1)].join(" · ")} |`);
    else if (system.startsWith("macOS") && fresh) rows.push(`| ${system} | Added in the hours after the release |`);
  }
  return [
    "<!-- downloads: made by release-downloads.yml -->",
    "## Downloads",
    "",
    "| System | Packages |",
    "| --- | --- |",
    ...rows,
    "",
    "The other files under Assets are checksums, signatures and small updates that NotepadEX downloads by itself.",
    "<!-- /downloads -->",
  ].join("\n");
}

// Before the first heading, so after the introduction of a summary.
function withDownloads(release) {
  const notes = (release.body ?? "").replace(/\r\n/g, "\n").replace(DOWNLOADS, "\n\n").trim();
  const at = notes.search(/^#{1,6} /m);
  const [before, after] = at < 0 ? [notes, ""] : [notes.slice(0, at), notes.slice(at)];
  return [before.trim(), section(release), after.trim()].filter(Boolean).join("\n\n") + "\n";
}

function update(release) {
  const body = withDownloads(release);
  if (process.env.DRY_RUN) return console.log(body);
  if (body.trim() === (release.body ?? "").replace(/\r\n/g, "\n").trim()) return console.log(`${release.tag_name}: up to date`);
  gh(["-X", "PATCH", `repos/${repo}/releases/${release.id}`, "--input", "-", "--silent"], JSON.stringify({ body }));
  console.log(`${release.tag_name}: links updated`);
}

const tag = process.argv[2];
if (tag && !/^v\d[\w.-]*$/.test(tag)) throw new Error(`not a release: ${tag}`);
if (tag) {
  update(JSON.parse(gh([`repos/${repo}/releases/tags/${tag}`])));
} else {
  const releases = JSON.parse(gh([`repos/${repo}/releases?per_page=10`])).filter((r) => !r.draft && /^v\d/.test(r.tag_name));
  releases.filter((r, i) => i === 0 || (r.body ?? "").match(DOWNLOADS)).forEach(update);
}
