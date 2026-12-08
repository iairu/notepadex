// Draws static/logo/social.png from tools/social.html. Needs Playwright,
// which is not a dependency of the site: run it only when the picture changes.
//
//   node tools/social.cjs
const { chromium } = require("playwright");
const path = require("node:path");
const { pathToFileURL } = require("node:url");

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1200, height: 630 } });
  await page.goto(pathToFileURL(path.join(__dirname, "social.html")).href);
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: path.join(__dirname, "..", "static", "logo", "social.png") });
  await browser.close();
})();
