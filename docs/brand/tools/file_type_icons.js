// Makes the icons of the file types in docs/brand/file-icons/types.tsv: the
// NotepadEX document icon (file_icon.js) with the icon of Material Icon Theme
// in the corner, in ink on the colour of the type.
//
//   npm pack material-icon-theme@5.39.0 && tar xzf material-icon-theme-5.39.0.tgz
//   node docs/brand/tools/file_type_icons.js package     (needs Playwright and Python Pillow)
//
// Writes docs/brand/file-icons/<key>.svg and <key>.ico (in notepadex.exe,
// crates/notepadex/build.rs), packaging/macos/file-icons/<key>.icns, and the
// types in installer/FileTypes.wxs and packaging/macos/Info.plist.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');
const { chromium } = require('playwright');

const root = path.join(__dirname, '../../..');
const icons = path.join(process.argv[2] || 'package', 'icons');
const out = path.join(root, 'docs/brand/file-icons');
const outMac = path.join(root, 'packaging/macos/file-icons');
// Files that run when they are opened, by Windows or by the usual installer of
// their language. When a program offers to open such a type, Windows can ask
// which one to use instead of running the file, also for a script that starts
// it. The same list is in crates/notepadex/src/file_type_icons.rs.
const RUN = '.bat .cmd .vbs .js .reg .ps1 .py .pyw .rb .pl .lua .sh .ahk .au3'.split(' ');
const INK = '#0D0D12', PAPER = '#FFFFFF', FOLD = '#D7D7DC', LINE = '#9A9AA6';

const types = fs.readFileSync(path.join(out, 'types.tsv'), 'utf8').split(/\r?\n/)
  .filter((l) => l && !l.startsWith('#'))
  .map((l) => {
    const [id, key, name, icon, colour, exts] = l.split('\t');
    return { id, key, name, icon, colour, exts: exts.split(' ') };
  });

// Icons that in one ink would be a plain block, or that would be the same as
// another one: only their sign, in shades, or drawn here.
const letters = (svg, x, y) => {
  // a square with the letters cut out: the letters alone
  const cut = svg.match(/ d="M2 2v12h12V2zm\d+ \d+([^"]+)"/)[1];
  return `<path fill="${INK}" d="M${x} ${y}${cut}"/>`;
};
const GLYPHS = {
  // a page with the sign cut out: the sign alone
  pdf: (svg) => {
    const sign = svg.match(/ d="([^"]+)"/)[1].split('m4.93 10.44')[1];
    return `<path fill="${INK}" fill-rule="evenodd" d="M10.93 12.44${sign}"/>`;
  },
  javascript: (svg) => letters(svg, 8, 8),
  typescript: (svg) => letters(svg, 6, 8),
  // its facets
  dart: (svg, colour) => svg.replace(/^<svg[^>]*>|<\/svg>$/g, '')
    .replace(/#4fc3f7/g, mix(colour, 0.6)).replace(/#64b5f6/g, mix(colour, 0.35)).replace(/#01579b/g, INK),
  // a table, for .csv: the theme has the page of Excel for both
  grid: () => `<path fill="${INK}" fill-rule="evenodd" d="M0 0H26V22H0Z M3 8H11.5V12H3Z M14.5 8H23V12H14.5Z M3 15H11.5V19H3Z M14.5 15H23V19H14.5Z"/>`,
  // two cards and the arrow between them
  cards: () => `<path fill="${INK}" d="M0 0H13V9H0Z M13 15H26V24H13Z M5 9H8V18H13V21H5Z"/>`,
};

// The ink with some of a colour in it.
function mix(colour, part) {
  const [a, b] = [INK, colour].map((c) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16)));
  return `#${a.map((v, i) => Math.round(v + (b[i] - v) * part).toString(16).padStart(2, '0')).join('')}`;
}

function glyph({ icon, colour }) {
  const file = [`${icon}.svg`, `${icon}.clone.svg`].map((f) => path.join(icons, f)).find(fs.existsSync);
  const svg = file ? fs.readFileSync(file, 'utf8').trim() : '';
  if (GLYPHS[icon]) return GLYPHS[icon](svg, colour);
  if (!svg) throw new Error(`no icon ${icon}`);
  const inner = svg.replace(/^<svg[^>]*>|<\/svg>$/g, '')
    // the empty square some have for their size
    .replace('<path d="M0 0h24v24H0z"/>', '')
    .replace(/(fill|stroke)="(?!none)[^"]*"/g, `$1="${INK}"`)
    .replace(/(fill|stroke):\s*(?!none)[^;"]+/g, `$1:${INK}`);
  // a colour given for the whole icon
  const all = svg.match(/^<svg[^>]*? fill="(?!none)[^"]*"/);
  return all ? `<g fill="${INK}">${inner}</g>` : inner;
}

// The page of file_icon.js. The corner is a little larger than there, and
// larger still in the small sizes, for the finer drawing in it.
function draw(type, size, box) {
  const small = size <= 24;
  const b = small ? 16 : 15, margin = small ? 2 : 3.5;
  const n = (v) => +v.toFixed(4);
  const side = Math.max(box.width, box.height), k = (32 - 2 * margin) / side;
  const x = 16 - k * (box.x + box.width / 2), y = 16 - k * (box.y + box.height / 2);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="${size}" height="${size}" role="img" aria-label="${xml(type.name)}"><title>${xml(type.name)}</title>
<path fill="${PAPER}" stroke="${INK}" stroke-width="1" stroke-linejoin="miter" d="M4.5 0.5H19.5L26.5 7.5V31.5H4.5Z"/>
<path fill="${FOLD}" stroke="${INK}" stroke-width="1" stroke-linejoin="miter" d="M19.5 0.5V7.5H26.5Z"/>
<path fill="${LINE}" d="M8 11H22V12.6H8Z M8 14.6H20V16.2H8Z M8 18.2H22V19.8H8Z M8 21.8H22V23.4H8Z M8 25.4H15V27H8Z"/>
<g transform="translate(${30 - b} ${31 - b})">
  <rect x="-1" y="-1" width="${b + 2}" height="${b + 2}" fill="${INK}"/>
  <g transform="scale(${b / 32})"><path fill="${type.colour}" d="M0 0H26L32 6V32H0Z"/><g transform="translate(${n(x)} ${n(y)}) scale(${n(k)})">${type.glyph}</g></g>
</g>
</svg>
`;
}

function xml(s) {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');
}

// Puts the lines between "<begin>" and "<end>" of a file.
function between(file, begin, end, text) {
  const all = fs.readFileSync(file, 'utf8');
  const from = all.indexOf(begin) + begin.length, to = all.indexOf(end);
  if (from < begin.length || to < from) throw new Error(`${file}: no place for the file types`);
  fs.writeFileSync(file, `${all.slice(0, from)}\n${text}${all.slice(to)}`);
}

(async () => {
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'file-type-icons-'));
  fs.mkdirSync(outMac, { recursive: true });
  const browser = await chromium.launch();
  const tab = await browser.newPage({ deviceScaleFactor: 1 });
  const jobs = [];
  for (const type of types) {
    type.glyph = glyph(type);
    await tab.setContent(`<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><g id="g">${type.glyph}</g></svg>`);
    const box = await tab.evaluate(() => {
      const { x, y, width, height } = document.getElementById('g').getBBox();
      return { x, y, width, height };
    });
    fs.writeFileSync(path.join(out, `${type.key}.svg`), draw(type, 256, box));
    for (const size of [16, 20, 24, 32, 40, 48, 64, 128, 256, 512]) {
      await tab.setViewportSize({ width: size, height: size });
      await tab.setContent(`<style>*{margin:0}svg{display:block}</style>${draw(type, size, box)}`);
      await tab.screenshot({ path: path.join(work, `${type.key}-${size}.png`), omitBackground: true });
    }
    jobs.push(type.key);
  }
  await browser.close();
  // Each size drawn at its own size (sharper than one picture scaled down).
  execFileSync('python3', ['-I', '-c', `
import sys
from PIL import Image
work, out, *keys = sys.argv[1:]
sizes = (16, 20, 24, 32, 40, 48, 64, 256)
for key in keys:
    imgs = [Image.open(f'{work}/{key}-{n}.png').convert('RGBA') for n in sizes]
    imgs[-1].save(f'{out}/{key}.ico', format='ICO', sizes=[(n, n) for n in sizes], append_images=imgs[:-1])
`, work, out, ...jobs], { stdio: 'inherit' });
  for (const key of jobs) {
    const png = (n) => path.join(work, `${key}-${n}.png`);
    execFileSync('python3', ['-I', path.join(root, 'packaging/macos/make-icns.py'),
      path.join(outMac, `${key}.icns`), png(512),
      ...[16, 32, 64, 128, 256].map((n) => `${n}=${png(n)}`)], { stdio: 'ignore' });
  }
  fs.rmSync(work, { recursive: true });

  between(path.join(root, 'packaging/macos/Info.plist'), '<!-- file types: file_type_icons.js -->', '    <!-- end of file types -->',
    types.map((t) => `    <dict>
      <key>CFBundleTypeName</key>
      <string>${xml(t.name)}</string>
      <key>CFBundleTypeIconFile</key>
      <string>${t.key}</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
${t.exts.map((e) => `        <string>${e.slice(1)}</string>\n`).join('')}      </array>
    </dict>
`).join(''));
  // .txt and .md are in NotepadEX.wxs: its finish page offers them. The others
  // offer NotepadEX under "Open with" and in Settings > Default apps, except
  // the ones that Windows runs. Those keep their file type (NotepadEX.batch),
  // for who has already made it the default.
  const offered = types.map((t) => ({ ...t, exts: t.exts.filter((e) => e !== '.md' && !RUN.includes(e)) }));
  const value = (key, name, v, more = '') => `<RegistryValue${key ? ` Key="${key}"` : ''}${name ? ` Name="${name}"` : ''} Value="${xml(v)}" Type="string"${more} />`;
  fs.writeFileSync(path.join(root, 'installer/FileTypes.wxs'), `<?xml version="1.0" encoding="utf-8"?>
<!-- Made by docs/brand/tools/file_type_icons.js from docs/brand/file-icons/types.tsv. -->
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
  <Fragment>
    <ComponentGroup Id="MoreFileTypes" Directory="INSTALLFOLDER">
      <Component Id="MoreFileTypes">
        ${value('', 'FileTypes', '1', ' KeyPath="yes"').replace('<RegistryValue', '<RegistryValue Root="HKLM" Key="Software\\NotepadEX"')}
${offered.map((t) => `        <RegistryKey Root="HKLM" Key="Software\\Classes\\NotepadEX.${t.key}">
          ${value('', '', t.name)}
          ${value('', 'FriendlyTypeName', t.name)}
          ${value('DefaultIcon', '', `[#NotepadExExe],-${t.id}`)}
          ${value('shell\\open\\command', '', '"[#NotepadExExe]" "%1"')}
        </RegistryKey>
${t.exts.map((e) => `        <RegistryValue Root="HKLM" Key="Software\\Classes\\${e}\\OpenWithProgids" Name="NotepadEX.${t.key}" Value="" Type="string" />
        <RegistryValue Root="HKLM" Key="Software\\NotepadEX\\Capabilities\\FileAssociations" Name="${e}" Value="NotepadEX.${t.key}" Type="string" />
`).join('')}`).join('')}      </Component>
    </ComponentGroup>
  </Fragment>
</Wix>
`);
  console.log(`wrote ${types.length} file types`);
})();
