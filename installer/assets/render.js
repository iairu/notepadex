// Renders the two bitmaps of the installer wizard from the brand book.
//
//   node installer/assets/render.js      (needs Playwright and ImageMagick)
//
// dialog.bmp, 493 x 312: the welcome and finish pages. The left panel is
//   Void with the official logo; the right side is the Windows dialog grey
//   (#F0F0F0), so the checkboxes of the finish page sit on it without a seam.
// banner.bmp, 493 x 58: the strip at the top of every other page.
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');
const { chromium } = require('playwright');

const here = __dirname;
const logo = (name) =>
  fs.readFileSync(path.join(here, '../../docs/brand/logo', name), 'utf8')
    .replace(/ width="[^"]*" height="[^"]*"/, '');

const base = `*{margin:0;padding:0;box-sizing:border-box}
body{font-family:"JetBrains Mono",monospace;-webkit-font-smoothing:antialiased}
svg{display:block}`;

const pages = {
  dialog: {
    width: 493, height: 312,
    html: `<style>${base}
      body{width:493px;height:312px;background:#F0F0F0}
      .panel{position:absolute;left:0;top:0;width:164px;height:312px;background:#0D0D12}
      .rule{position:absolute;left:160px;top:0;width:4px;height:312px;background:#FCEE0A}
      .logo{position:absolute;left:18px;top:26px;width:124px}
      .line{position:absolute;left:18px;bottom:24px;color:#A8A8B8;font-size:9px;line-height:14px;font-weight:500}
      </style>
      <div class="panel"><div class="logo">${logo('lockup-on-dark.svg')}</div>
      <div class="line">The notepad,<br>extended.</div></div><div class="rule"></div>`,
  },
  banner: {
    width: 493, height: 58,
    html: `<style>${base}
      body{width:493px;height:58px;background:#FFFFFF}
      .block{position:absolute;left:381px;top:0;width:112px;height:58px;background:#0D0D12}
      .rule{position:absolute;left:378px;top:0;width:3px;height:58px;background:#FCEE0A}
      .logo{position:absolute;left:10px;top:19px;width:92px}
      </style>
      <div class="rule"></div><div class="block"><div class="logo">${logo('lockup-on-dark.svg')}</div></div>`,
  },
};

(async () => {
  const browser = await chromium.launch();
  for (const [name, p] of Object.entries(pages)) {
    const page = await browser.newPage({ viewport: { width: p.width, height: p.height }, deviceScaleFactor: 1 });
    await page.setContent(`<!doctype html><body>${p.html}</body>`);
    const png = path.join(here, `${name}.png`);
    await page.screenshot({ path: png });
    execFileSync('convert', [png, '-alpha', 'off', '-type', 'TrueColor', `BMP3:${path.join(here, name + '.bmp')}`]);
    fs.unlinkSync(png);
    await page.close();
  }
  await browser.close();
})();
