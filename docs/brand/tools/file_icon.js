// Makes the NotepadEX document icon: the icon Windows, macOS and Linux show
// for files that open in NotepadEX (.txt, .md, ...). A paper page with a
// folded corner and text lines, and the small NotepadEX mark (the "EX" sheet)
// as a badge in the bottom-right corner.
//
//   node docs/brand/tools/file_icon.js     (needs Playwright and Python Pillow)
//
// Writes docs/brand/logo/file-icon.svg, docs/brand/logo/notepadex-file.ico,
// docs/brand/png/file-icon-<size>.png and packaging/macos/NotepadEX-document.icns.
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');
const { chromium } = require('playwright');

const root = path.join(__dirname, '../../..');
const Y = '#FCEE0A', INK = '#0D0D12', PAPER = '#FFFFFF', FOLD = '#D7D7DC', LINE = '#9A9AA6';

// The page, on a 32-unit grid like the mark: x 4..26, folded corner 6 units.
const page = 'M4.5 0.5H19.5L26.5 7.5V31.5H4.5Z';
const fold = 'M19.5 0.5V7.5H26.5Z';
const lines = [
  'M8 11H22V12.6H8Z', 'M8 14.6H20V16.2H8Z', 'M8 18.2H22V19.8H8Z',
  'M8 21.8H22V23.4H8Z', 'M8 25.4H15V27H8Z',
].join(' ');
// The small mark (docs/brand/logo/mark-small.svg), 32 units, drawn at 12/32
// in the corner on an ink keyline so it reads on the white page.
const markSheet = 'M0 0H26L32 6V32H0Z';
const markGlyphs = 'M4 6H14V10H4Z M4 14H12V18H4Z M4 22H14V26H4Z M16 6L20.6 6L22 9.784L23.4 6L28 6L24.3 16L28 26L23.4 26L22 22.216L20.6 26L16 26L19.7 16Z';
const s = 12 / 32;
const badge = `<g transform="translate(18 19)">
  <rect x="-1" y="-1" width="14" height="14" fill="${INK}"/>
  <g transform="scale(${s})"><path fill="${Y}" d="${markSheet}"/><path fill="${INK}" d="${markGlyphs}"/></g>
</g>`;

const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="256" height="256" role="img" aria-label="NotepadEX document"><title>NotepadEX document</title>
<path fill="${PAPER}" stroke="${INK}" stroke-width="1" stroke-linejoin="miter" d="${page}"/>
<path fill="${FOLD}" stroke="${INK}" stroke-width="1" stroke-linejoin="miter" d="${fold}"/>
<path fill="${LINE}" d="${lines}"/>
${badge}
</svg>
`;
fs.writeFileSync(path.join(root, 'docs/brand/logo/file-icon.svg'), svg);

const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512, 1024];
(async () => {
  const browser = await chromium.launch();
  const tab = await browser.newPage({ deviceScaleFactor: 1 });
  const pngs = {};
  for (const size of sizes) {
    await tab.setViewportSize({ width: size, height: size });
    const inner = svg.replace(/ width="256" height="256"/, ` width="${size}" height="${size}"`);
    await tab.setContent(`<style>*{margin:0}svg{display:block}</style>${inner}`);
    const file = path.join(root, `docs/brand/png/file-icon-${size}.png`);
    await tab.screenshot({ path: file, omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } });
    pngs[size] = file;
  }
  await browser.close();
  // Each size drawn at its own size (sharper than one picture scaled down).
  execFileSync('python3', ['-I', '-c', `
import sys
from PIL import Image
ico, _icns, *files = sys.argv[1:]
imgs = {int(f.rsplit('-',1)[1][:-4]): Image.open(f).convert('RGBA') for f in files}
big = imgs[256]
big.save(ico, format='ICO', sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 256)],
         append_images=[imgs[n] for n in (16, 20, 24, 32, 40, 48, 64)])
`, path.join(root, 'docs/brand/logo/notepadex-file.ico'),
     path.join(root, 'packaging/macos/NotepadEX-document.icns'),
     ...Object.values(pngs)], { stdio: 'inherit' });
  // The .icns as iconutil writes it (RGBA entries, ARGB at 16 and 32).
  execFileSync('python3', ['-I', path.join(root, 'packaging/macos/make-icns.py'),
    path.join(root, 'packaging/macos/NotepadEX-document.icns'), pngs[1024],
    ...[16, 32, 64, 128, 256, 512].map((n) => `${n}=${pngs[n]}`)], { stdio: 'inherit' });
  console.log('wrote file-icon.svg, notepadex-file.ico, file-icon-*.png, NotepadEX-document.icns');
})();
