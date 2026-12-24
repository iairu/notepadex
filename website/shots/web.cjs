// The two pictures of the web app: node website/shots/web.cjs [folder] [address]
// Needs Playwright with its Chromium, and Python with Pillow for the WebP files.
const { chromium } = require("playwright");
const { execFileSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const out = process.argv[2] || path.join(__dirname, "..", "static", "docs-img");
const address = process.argv[3] || "https://www.notepadex.com/app/";
const proxy = process.env.HTTPS_PROXY && { server: process.env.HTTPS_PROXY };
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "web-shots-"));

const NOTE = "Hello from the web app\n\nIt runs in the browser: nothing to install, and\nthe documents stay on this device.\n";
const LONG = Array.from({ length: 40 }, (_, i) => `line ${i + 1} of a document`).join("\n");

async function app(browser, size, touch, text) {
  const context = await browser.newContext({ viewport: size, deviceScaleFactor: 1.5, hasTouch: touch, isMobile: touch });
  const page = await context.newPage();
  await page.goto(address, { timeout: 60000 });
  await page.waitForTimeout(8000);
  await page.mouse.click(size.width / 2, size.height / 2);
  for (const line of text.split("\n")) {
    if (line) await page.keyboard.insertText(line);
    await page.keyboard.press("Enter");
  }
  await page.waitForTimeout(800);
  return page;
}

async function shot(page, name) {
  await page.waitForTimeout(1200);
  await page.screenshot({ path: path.join(tmp, name) });
}

// parts side by side, `columns` in a row, with a gap between them
function join(name, parts, columns) {
  execFileSync("python3", ["-c", `
import sys
from PIL import Image
out, columns, *parts = sys.argv[1:]
ims = [Image.open(p).convert("RGB") for p in parts]
n, (w, h), gap = int(columns), ims[0].size, 24
rows = -(-len(ims) // n)
all = Image.new("RGB", (n * w + (n - 1) * gap, rows * h + (rows - 1) * gap), "#8b90a5")
for i, im in enumerate(ims):
    all.paste(im, (i % n * (w + gap), i // n * (h + gap)))
all.thumbnail((2000, 2000), Image.LANCZOS)
all.save(out, quality=84, method=6)
`, path.join(out, `${name}.webp`), String(columns), ...parts.map((p) => path.join(tmp, p))]);
}

(async () => {
  const browser = await chromium.launch({ proxy, args: ["--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"] });
  const desktop = { width: 1280, height: 800 };
  const phone = { width: 932, height: 430 };
  await Promise.all([
    (async () => {
      const page = await app(browser, desktop, false, NOTE);
      await shot(page, "1.png");
      await page.mouse.click(14, 47);
      await shot(page, "2.png");
      await page.keyboard.press("Escape");
      await page.mouse.click(275, 47);
      await page.waitForTimeout(600);
      await page.mouse.click(300, 72);
      await shot(page, "4.png");
      await page.keyboard.press("Escape");
      await page.waitForTimeout(600);
      await page.keyboard.press("Control+F");
      await shot(page, "3.png");
      join("web-app-desktop", ["1.png", "2.png", "3.png", "4.png"], 2);
    })(),
    (async () => {
      const page = await app(browser, phone, true, LONG);
      await shot(page, "5.png");
      await page.keyboard.press("Control+Home");
      await shot(page, "6.png");
      // the menu bar scrolls under the pointer: back to Settings
      await page.mouse.click(275, 47);
      await page.waitForTimeout(800);
      await page.mouse.move(191, 47, { steps: 4 });
      await shot(page, "7.png");
      join("web-app-phone", ["5.png", "6.png", "7.png"], 1);
    })(),
  ]);
  await browser.close();
  fs.rmSync(tmp, { recursive: true });
})();
