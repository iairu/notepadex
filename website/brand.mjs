// Turns docs/brand/README.md into the pages of the brand book under /brand/,
// and copies the logo files, the figures and the tokens to /brand/assets/.
//
// The book stays in one place, docs/brand. Nothing here repeats its text.
// The converter covers the Markdown the book uses: headings, paragraphs,
// lists, tables, images, links, bold and code.

import { cp, mkdir, readdir, readFile, stat } from "node:fs/promises";
import path from "node:path";

const esc = (s) =>
  String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");

const slug = (s) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");

// The chapters, in reading order. `sections` are the "## " headings of the
// README that make up the page. The first chapter also takes the introduction.
const CHAPTERS = [
  {
    url: "/brand/",
    nav: "Overview",
    title: "NotepadEX brand book",
    seoTitle: "NotepadEX brand book: logo, colours, type and voice",
    summary: "The NotepadEX brand book: the name, the official logo, the colour palette, JetBrains Mono, shape and voice, with the logo files to download.",
    sections: ["Brand core", "Name"],
    intro: true,
  },
  {
    url: "/brand/logo/",
    nav: "Logo",
    title: "Logo",
    seoTitle: "NotepadEX logo: the lockup, the mark and how to use them",
    summary: "The official NotepadEX logo: the idea behind the EX sheet, its construction on a 32 unit grid, which file to use, clear space, sizes and misuse.",
    sections: ["Logo"],
  },
  {
    url: "/brand/colour/",
    nav: "Colour",
    title: "Colour",
    seoTitle: "NotepadEX colour palette: hex values, tokens and contrast",
    summary: "The NotepadEX palette: Signal Yellow #FCEE0A, Arc Cyan #00F0FF and Void #0D0D12, with every token, the Day theme and the contrast ratios.",
    sections: ["Colour"],
  },
  {
    url: "/brand/typography/",
    nav: "Typography",
    title: "Typography",
    seoTitle: "NotepadEX typography: JetBrains Mono and the type scale",
    summary: "NotepadEX sets its wordmark, headings, labels and code in JetBrains Mono and its running text in the system sans. The type scale, sizes and rules.",
    sections: ["Typography"],
  },
  {
    url: "/brand/shape-and-layout/",
    nav: "Shape and layout",
    title: "Shape and layout",
    seoTitle: "NotepadEX shape and layout: corners, rules and the dot grid",
    summary: "The shapes of the NotepadEX brand: square corners, one clipped corner at 45 degrees, rules in place of shadows, a 4px grid and the dot grid.",
    sections: ["Shape and layout"],
  },
  {
    url: "/brand/voice/",
    nav: "Voice",
    title: "Voice",
    seoTitle: "NotepadEX voice: how the project writes",
    summary: "NotepadEX talks like a good status bar: short, exact and calm. The rules for wording, with examples of what to write and what to avoid.",
    sections: ["Voice"],
  },
  {
    url: "/brand/application/",
    nav: "In the application",
    title: "In the application",
    seoTitle: "The NotepadEX brand in the application and beside others",
    summary: "Where the NotepadEX brand applies in the editor and where it stays out, the NotepadEX Night theme, and how to name Dolisty and the palette.",
    sections: ["In the application", "Other people's brands"],
  },
  {
    url: "/brand/downloads/",
    nav: "Logo files",
    title: "Logo files and tokens",
    seoTitle: "Download the NotepadEX logo: SVG, PNG, ICO and tokens",
    summary: "Download the official NotepadEX logo as SVG, the application icon as PNG and ICO, and the colour and type tokens as CSS and JSON.",
    downloads: true,
  },
];

const LOGO_NOTES = {
  "lockup-on-dark.svg": ["Logo, on dark", "The official logo, default version. For Void or any dark ground.", "dark"],
  "lockup-on-light.svg": ["Logo, on light", "The official logo for Paper or white.", "light"],
  "lockup-ink.svg": ["Logo, ink", "One colour. On Signal Yellow, and for print and engraving.", "yellow"],
  "lockup-paper.svg": ["Logo, paper", "One colour. On photographs and dark colours other than Void.", "dark"],
  "mark.svg": ["Mark", "The mark alone, 32 px and larger.", "dark"],
  "mark-ink.svg": ["Mark, ink", "One colour. The letters are cut out of the sheet.", "yellow"],
  "mark-paper.svg": ["Mark, paper", "One colour, for dark grounds.", "dark"],
  "mark-small.svg": ["Mark, small cut", "For 16 px and 24 px: heavier letters, a smaller clip.", "dark"],
  "mark-small-ink.svg": ["Mark, small cut, ink", "The small cut in one colour.", "yellow"],
  "mark-small-paper.svg": ["Mark, small cut, paper", "The small cut in one colour, for dark grounds.", "dark"],
  "app-icon.svg": ["Application icon", "The sheet on a Void tile, for platforms that mask icons to their own shape.", "light"],
};

async function svgSize(file) {
  const head = (await readFile(file, "utf8")).slice(0, 400);
  const box = head.match(/viewBox="[\d.]+ [\d.]+ ([\d.]+) ([\d.]+)"/);
  return box ? { w: Number(box[1]), h: Number(box[2]) } : null;
}

export async function brandPages({ brandDir, outDir, repo }) {
  let readme;
  try {
    readme = await readFile(path.join(brandDir, "README.md"), "utf8");
  } catch {
    throw new Error(`The brand book was not found at ${brandDir}. On Vercel, the project must include files outside its root directory.`);
  }

  // The files the book refers to, so that a file name in the text can link to it.
  const assets = new Set(["tokens.css", "tokens.json"]);
  for (const dir of ["logo", "png", "figures"]) {
    for (const name of await readdir(path.join(brandDir, dir))) assets.add(`${dir}/${name}`);
  }
  await mkdir(outDir, { recursive: true });
  for (const item of ["logo", "png", "figures", "tokens.css", "tokens.json"]) {
    await cp(path.join(brandDir, item), path.join(outDir, item), { recursive: true });
  }
  const sizes = {};
  for (const a of assets) if (a.endsWith(".svg")) sizes[a] = await svgSize(path.join(brandDir, a));

  const href = (target) => {
    if (/^(https?:|#|\/)/.test(target)) return target;
    const clean = target.replace(/\/$/, "");
    if (clean === "logo" || clean === "png") return "/brand/downloads/";
    if (assets.has(clean)) return `/brand/assets/${clean}`;
    return `${repo}/blob/main/docs/brand/${clean}`;
  };

  function inline(src) {
    const codes = [];
    let s = src.replace(/`([^`]+)`/g, (_, c) => {
      codes.push(c);
      return `\u0000${codes.length - 1}\u0000`;
    });
    s = esc(s);
    s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, label, target) => {
      // Code inside a link label stays plain: the link is already there.
      const plain = label.replace(/\u0000(\d+)\u0000/g, (_m, i) => `<code>${esc(codes[Number(i)])}</code>`);
      return `<a href="${href(target)}">${plain}</a>`;
    });
    s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
    s = s.replace(/\u0000(\d+)\u0000/g, (_, i) => {
      const c = codes[Number(i)];
      const code = `<code>${esc(c)}</code>`;
      // A colour value gets a swatch beside it.
      if (/^#[0-9A-Fa-f]{6}$/.test(c)) return `<span class="hex"><span class="chip" style="background:${c}"></span>${code}</span>`;
      return assets.has(c) ? `<a class="file" href="/brand/assets/${c}">${code}</a>` : code;
    });
    return s;
  }

  // Renders Markdown lines to HTML. `shift` moves heading levels: with 1,
  // "###" becomes <h2>.
  function render(lines, shift) {
    const html = [];
    let i = 0;
    const cells = (row) =>
      row
        .trim()
        .replace(/^\||\|$/g, "")
        .split("|")
        .map((c) => c.trim());
    while (i < lines.length) {
      const line = lines[i];
      if (!line.trim() || (line.trim().startsWith("<!--") && line.trim().endsWith("-->"))) {
        i++;
      } else if (/^#{2,4} /.test(line)) {
        const level = Math.max(2, line.match(/^#+/)[0].length - shift);
        const label = line.replace(/^#+ /, "");
        html.push(`<h${level} class="heading${level > 2 ? " sub" : ""}" id="${slug(label)}">${inline(label)}</h${level}>`);
        i++;
      } else if (/^!\[/.test(line)) {
        const m = line.match(/^!\[([^\]]*)\]\(([^)]+)\)/);
        const size = sizes[m[2]];
        html.push(`<figure><img src="${href(m[2])}" alt="${esc(m[1])}"${size ? ` width="${size.w}" height="${size.h}"` : ""} loading="lazy" decoding="async"></figure>`);
        i++;
      } else if (/^\|/.test(line)) {
        const head = cells(line);
        i += 2;
        const rows = [];
        while (i < lines.length && /^\|/.test(lines[i])) rows.push(cells(lines[i++]));
        html.push(
          `<div class="table-wrap"><table><thead><tr>${head.map((c) => `<th scope="col">${inline(c)}</th>`).join("")}</tr></thead><tbody>${rows
            .map((r) => `<tr>${r.map((c) => `<td>${inline(c)}</td>`).join("")}</tr>`)
            .join("")}</tbody></table></div>`,
        );
      } else if (/^(- |\d+\. )/.test(line)) {
        const ordered = /^\d/.test(line);
        const items = [];
        while (i < lines.length && /^(- |\d+\. )/.test(lines[i])) items.push(lines[i++].replace(/^(- |\d+\. )/, ""));
        html.push(`<${ordered ? "ol" : "ul"}>${items.map((t) => `<li>${inline(t)}</li>`).join("")}</${ordered ? "ol" : "ul"}>`);
      } else {
        const para = [];
        while (i < lines.length && lines[i].trim() && !/^(#{2,4} |!\[|\||- |\d+\. |<!--)/.test(lines[i])) para.push(lines[i++]);
        html.push(`<p>${inline(para.join(" "))}</p>`);
      }
    }
    return html.join("\n");
  }

  // Split the README at its "## " headings.
  const all = readme.split("\n");
  const sections = {};
  const intro = [];
  let name = null;
  for (const line of all) {
    if (line.startsWith("# ")) continue;
    if (line.startsWith("## ")) {
      name = line.slice(3).trim();
      sections[name] = [];
    } else if (name) sections[name].push(line);
    else intro.push(line);
  }
  const version = (readme.match(/Version (\d+(?:\.\d+)*)/) ?? [])[1] ?? "";

  // Parts of the book that are notes for the repository, not for readers of the site.
  const dropSub = (lines, heading) => {
    const start = lines.findIndex((l) => l.trim() === `### ${heading}`);
    if (start < 0) return lines;
    let end = lines.findIndex((l, n) => n > start && /^#{2,3} /.test(l));
    if (end < 0) end = lines.length;
    return [...lines.slice(0, start), ...lines.slice(end)];
  };

  async function downloadsBody() {
    const logos = [];
    for (const [file, [label, note, ground]] of Object.entries(LOGO_NOTES)) {
      if (!assets.has(`logo/${file}`)) continue;
      const size = sizes[`logo/${file}`];
      logos.push(
        `<li class="asset"><a class="asset-preview on-${ground}" href="/brand/assets/logo/${file}" download><img src="/brand/assets/logo/${file}" alt="${esc(`NotepadEX ${label.toLowerCase()}`)}"${size ? ` width="${size.w}" height="${size.h}"` : ""} loading="lazy" decoding="async"></a><p class="asset-name"><a href="/brand/assets/logo/${file}" download><code>${file}</code></a></p><p class="small">${esc(note)}</p></li>`,
      );
    }
    const rasters = [];
    for (const a of [...assets].filter((x) => x.startsWith("png/") || x.endsWith(".ico")).sort((x, y) => x.localeCompare(y, "en", { numeric: true }))) {
      const bytes = (await stat(path.join(brandDir, a))).size;
      rasters.push(`<tr><td><a class="file" href="/brand/assets/${a}" download><code>${a}</code></a></td><td>${bytes < 1024 ? `${bytes} B` : `${Math.round(bytes / 1024)} kB`}</td></tr>`);
    }
    return `<h1 class="title">Logo files and tokens</h1>
<p class="lead">The official NotepadEX logo is the lockup: the word "Notepad" followed by the EX sheet. Download it here as SVG. Read <a href="/brand/logo/">the logo chapter</a> before you use it.</p>
<h2 class="heading" id="logo-svg">Logo and mark, SVG</h2>
<ul class="assets">
${logos.join("\n")}
</ul>
<h2 class="heading" id="icons">Icons and banner, PNG and ICO</h2>
<p>Raster exports of the mark from 16 px to 1024 px. The 16 px and 24 px sizes use the small cut.</p>
<div class="table-wrap"><table><thead><tr><th scope="col">File</th><th scope="col">Size</th></tr></thead><tbody>
${rasters.join("\n")}
</tbody></table></div>
<h2 class="heading" id="tokens">Tokens</h2>
<p>Every colour, type style and spacing step of the brand, for use in code.</p>
<ul>
<li><a class="file" href="/brand/assets/tokens.css" download><code>tokens.css</code></a>: CSS custom properties and type classes.</li>
<li><a class="file" href="/brand/assets/tokens.json" download><code>tokens.json</code></a>: the same values with usage notes.</li>
</ul>
<h2 class="heading" id="terms">Terms of use</h2>
<p>Use the logo to refer to NotepadEX. Do not change it, and do not use it in a way that suggests NotepadEX endorses your product. The source of every file, and the script that draws the logo, is in <a href="${repo}/tree/main/docs/brand">docs/brand</a> in the repository.</p>`;
  }

  const pages = [];
  for (const c of CHAPTERS) {
    let body;
    if (c.downloads) {
      body = await downloadsBody();
    } else {
      const parts = [`<h1 class="title">${esc(c.title)}</h1>`];
      if (c.intro) parts.push(render(intro, 1));
      c.sections.forEach((s, n) => {
        if (!sections[s]) throw new Error(`docs/brand/README.md has no "## ${s}" section. Update CHAPTERS in website/brand.mjs.`);
        const lines = dropSub(sections[s], "Where the values come from");
        // The first section's heading is the page title, unless the page has its own.
        if (n > 0 || c.intro) parts.push(`<h2 class="heading" id="${slug(s)}">${esc(s)}</h2>`);
        parts.push(render(lines, n > 0 || c.intro ? 0 : 1));
      });
      body = parts.join("\n");
    }
    pages.push({ ...c, body });
  }

  // The book's own date: "approved on 8 Dec 2026".
  let updated;
  const when = readme.match(/approved on (\d+ \w+ \d{4})/);
  if (when) {
    const d = new Date(`${when[1]} UTC`);
    if (!Number.isNaN(d.getTime())) updated = d.toISOString().slice(0, 10);
  }

  return { pages, version, updated };
}
