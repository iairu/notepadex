// Takes the pictures of a website that File > Publish Notes as Website made:
//   node site.cjs <folder> <folder for the pictures>
const { chromium } = require("playwright");
const { pathToFileURL } = require("url");
const path = require("path");

(async () => {
  const [site, out] = process.argv.slice(2);
  const page = (name) => pathToFileURL(path.resolve(site, name)).href;
  const browser = await chromium.launch();
  const view = await browser.newPage({ viewport: { width: 1200, height: 760 } });
  await view.goto(page("garden.html"));
  await view.fill("#nx-query", "compost");
  await view.waitForSelector("#nx-found a");
  await view.screenshot({ path: path.join(out, "published-notes.png") });
  await view.goto(page("graph.html"));
  await view.waitForTimeout(300);
  await view.screenshot({ path: path.join(out, "published-graph.png") });
  await browser.close();
})();
