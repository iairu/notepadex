# NotepadEX website

The source of the NotepadEX website, deployed on Vercel as the project `notepadex`.

The pages and the menu follow a classic editor website layout: Home, Download, News, Online Help, Resources, Comparison, RSS, Donate and Author, plus the brand book, with the logo, the current version and the menu in a column on the left. The text is written for NotepadEX. The look follows the [brand book](../docs/brand/README.md).

## Build

You need Node 20 or later. The build has no dependencies to install.

```sh
cd website
node build.mjs
```

The site is written to `dist/`. To look at it, serve that folder, for example with `python3 -m http.server -d dist`.

## Change the content

| To | Do this |
| --- | --- |
| Edit a page | Edit its file in `content/pages/`. |
| Add a news item | Add `content/news/YYYY-MM-DD-slug.html`. It appears in the News list and the RSS feed. |
| Add a release | Nothing to do: publishing it on GitHub is enough. The build reads the releases from GitHub (`releases.mjs`) and makes a page for each one from its files and notes. To write the page by hand instead, add `content/downloads/v<version>.html` with a `date:` line; it wins over the generated one. The newest published stable release becomes the "Current version" in the menu column, the download buttons and `/downloads/latest/<package>/`. Set `NOTEPADEX_OFFLINE=1` to build without asking GitHub, or `GITHUB_TOKEN` to avoid its limit of 60 requests an hour. |

Each content file starts with `key: value` lines (`title`, `summary`, and `date` for a release), then a line with `---`, then the HTML of the page body. In the body, `{{repo}}` is the address of the GitHub repository and, in a release, `{{version}}` is the version number and `{{downloads}}` the table of its files.

A release page follows this outline:

```html
title: Download NotepadEX v0.1.0
date: 2027-01-31
summary: The first Windows release.
---
<h3 class="heading">Download x64</h3>
<ul>
  <li><a href="{{repo}}/releases/download/v{{version}}/NotepadEX-{{version}}-windows-x64.zip">Portable (zip)</a></li>
  <li><a href="{{repo}}/releases/download/v{{version}}/NotepadEX-{{version}}-windows-x64.zip.sha256">SHA-256 digest</a></li>
</ul>
<h3 class="heading">Download source code</h3>
<p><a href="{{repo}}/releases/tag/v{{version}}">Source code on GitHub</a></p>
<h3 class="heading">New features and bug fixes</h3>
<ol>
  <li>Add: ...</li>
  <li>Fix: ...</li>
</ol>
```

## The crash counter

`api/crash.js` is the only part of the site that runs on Vercel's servers. It counts the crashes for which somebody pressed **Count This Crash** in NotepadEX (`crates/notepadex/src/crash/count.rs`), in the private Blob store `notepadex-crash-counts` of the project. It needs the package `@vercel/blob`, which Vercel installs from `package-lock.json`; building the pages still needs none.

The counts are at <https://notepadex-ondrej-spaniks-projects.vercel.app/api/crash/>, for members of the Vercel team only: Vercel asks for the login on every address of the project but notepadex.com, where that page does not exist. Keep Settings > Deployment Protection on.

To test it: `npm ci && node --test test/crash.test.mjs`.

## The brand book

The pages under `/brand/` are built from `docs/brand/README.md` by `brand.mjs`: one page per chapter, with the figures, the logo files and the tokens copied to `/brand/assets/`. To change the book, change `docs/brand`. The list of chapters, with the title and the description of each page, is `CHAPTERS` at the top of `brand.mjs`. The "Files", "Open questions" and "Where the values come from" parts of the book are notes for the repository and are not published.

## The documentation

The pages under `/docs/` are built by `docs.mjs` from `content/docs/`, in the layout of Dolisty's docs: a search field (Ctrl K), the sections as tabs under the header, a sidebar with every page of the section, a table of contents beside each page, and Previous / Next at the bottom.

- `content/docs/nav.mjs` lists the sections and the order of their pages. Each page is `en/<section>/<page>.html`, and each section has its overview in `en/<section>.html`; `en/index.html` is the docs home.
- A page starts with a comment holding `title`, `description` (70 to 160 characters), and optionally `nav` (a shorter name for the sidebar), `seo` (the title for search engines, at most 48 characters, as " | NotepadEX Docs" follows it) and `new: 0.6.7` (a "New in 0.6.7" badge, for a page about something that version added or changed; it goes into the English page only, and the translations show it too). Take the badge off when the version is a few releases old. The build fails when a title or description is too long or a link points to a missing page.
- `<h2>` and `<h3>` get ids and go into the table of contents. Pictures are `/docs-img/<name>.webp` from `static/docs-img/` and need an `alt`; their sizes are filled in. Most are taken from the program by [`shots/take.py`](shots/README.md).
- Where the steps differ by platform, `<div class="os"><div data-os="windows" data-label="Windows">...</div><!-- /panel --> ... </div><!-- /os -->` shows tabs that remember the reader's choice. `data-os` takes `windows`, `mac`, `linux` and `web`, several separated by commas.
- `<ol class="steps" data-howto="...">` is also written as HowTo data, and `<details class="faq">` as FAQPage data. Each page also gets TechArticle and breadcrumb data, and the home a search box for search engines.
- The docs are changed in English only. A section that a page's translations do not have yet shows in English on the translated pages, in its place, and one taken out of the English page disappears from them. `content/docs/translated.json` lists the headings that the translations of each page have. After translating the new sections of a page into every language, run `node tools/translated-sections.mjs <section>/<page>` to update its list. When you reword an English heading, its id changes and its section shows in English too; give the heading its old id (`<h2 id="...">`) if the translations are still right.
- `{{repo}}`, `{{issues}}`, `{{newissue}}` and `{{version}}` are replaced as on the other pages.
- The words of the frame (header, search, footer) are in `content/docs/i18n/<lang>.json`. A translation goes into `content/docs/<lang>/` with the same file names, and is published under `/<lang>/docs/` with `hreflang` links between the languages; `LANGS` in `docs.mjs` lists them.

The program's Help Book has the same pages, in English and every translation (`crates/notepadex/src/help`). `build.rs` puts them into the desktop program, and `tools/help-pages.mjs` writes them to `dist/app/help/` for the web app.

### The Reference section

`en/reference/` is written by the program, from the same lists as the Reference chapter of its Help Book. Do not edit those pages by hand. After a change of a command, a key or a setting, the test `uitest::help::website_reference` fails on Linux; write them again with

```sh
NOTEPADEX_WRITE_REFERENCE=1 cargo test -p notepadex website_reference
```

`/help/` leads to `/docs/` (`vercel.json`), so notepadex.com/help/code/git/ works too.

## Search engines and AI assistants

The build takes care of these for every page, so a new page needs only a `title` and a `summary`:

| What | Where it comes from |
| --- | --- |
| Title | `seotitle` if the file has one, otherwise `title` followed by "NotepadEX". At most 65 characters. |
| Description | `summary`. Between 70 and 160 characters. The build stops if a title or a description is out of range. |
| Canonical address | `SITE_URL`, by default `https://www.notepadex.com`. |
| Sharing picture | `static/logo/social.png`, drawn from `tools/social.html` by `node tools/social.cjs` (needs Playwright). |
| Structured data | JSON-LD on every page: the project, the site, the page and its breadcrumbs. The home page adds the software and the questions and answers, a news item adds the article. |
| `sitemap.xml`, `robots.txt`, `index.xml`, `llms.txt` | Written by the build from the same content. `updated: YYYY-MM-DD` in a page sets its date in the sitemap. |

On any page, a question is `<h3 class="heading sub faq-q">` followed by one `<p>` with the answer. Each pair is also published as structured data.

AI assistants answer from what their crawlers read, so:

- **Everything has to be in the HTML.** Most of those crawlers run no scripts. `prerender.mjs` runs the script of the comparison page while the site is built and writes its tables into the page, in every language. Do the same for another page that draws its content itself.
- **Answers must be up to date.** When a feature lands, look for the sentences that said it was missing, above all in the docs' FAQ and "Coming from Notepad++", in every language. An assistant repeats them.
- **Say it in the first sentence**, with a number, a version or a source where there is one, and say what NotepadEX lacks too.
- **Dates must be true.** The docs' dates come from git. Vercel has only the last commits, so `docs.mjs` gets the history from GitHub there.
- `FEATURES` in `build.mjs` is the list of features in the structured data and in `llms.txt`, which also has the facts (price, systems, packages). Google says it does not use `llms.txt`; other tools may.
- `/notepad-plus-plus-alternatives/` names other programs. Check it against its sources now and then, and change the date in its text.

After each deployment, the [website workflow](../.github/workflows/website.yml) sends the addresses of the changed pages to [IndexNow](https://www.indexnow.org), which Bing uses (`tools/indexnow.mjs`). `node website/tools/indexnow.mjs --dry-run x 2027-01-01` lists the ones changed since a day without sending anything.

## The web app

`/app/` is the NotepadEX web app: the desktop program (`crates/notepadex`) compiled to WebAssembly. `static/app/` holds its page, manifest, service worker and icons; `build-app.sh` compiles the program and puts it beside them in `dist/app/`.

```sh
cd website
node build.mjs && bash build-app.sh
python3 -m http.server -d dist    # then open http://localhost:8000/app/
```

You need Rust (`rustup`). The script adds the `wasm32-unknown-unknown` target and downloads the `wasm-bindgen` tool in the version `Cargo.lock` asks for (into `.tools/`) and compares it with the checksum in the script. When the script has no checksum for that version yet, Cargo builds the tool instead. If `wasm-opt` from Binaryen is installed, it is used to make the download smaller.

When Chrome or Chromium is installed, the script takes the app apart: what it needs to start stays in `notepadex_bg.wasm`, and the rest goes to `parts/`, which loads when the editor is there. [docs/WEB_PARTS.md](../docs/WEB_PARTS.md) explains how. Without Chrome the app stays in one piece.

The language servers of the web app are web workers in `dist/app/lsp/`. Their code is in `crates/nex-lsp/web`; the script installs its npm packages and bundles them. `npm test` in that folder runs their tests.

What runs the code of Zed extensions in the web app is in `dist/app/ext/`, built in the same way from `crates/nex-ext-host/web`.

Each NotepadEX plugin runs in a worker of its own, `static/app/plugin-worker.js`. With Chrome on the build machine, `plugins-check.mjs` checks at the end that a plugin with an endless loop is ended and doesn't hold up the page.

Long texts are searched, compared and parsed for their colours in two workers, `static/app/work.js`: each is a second copy of the program without a window, and gets copies of the texts (`crates/notepadex/src/platform/web_work.rs`). Workers that share the program's memory would need the headers COOP and COEP, which break the frames of extensions and of printing. Where no worker starts, the page does the work itself. `work-check.mjs` checks at the end that both are used.

The script stamps the page and the service worker with a hash of the build. A new build therefore replaces the copy that browsers and home screen apps keep for use without a connection.

### Which scripts may run

Every page has a Content-Security-Policy in a `<meta>` element, which `csp.mjs` writes: only scripts from the site itself and the ones inside the page, listed by their hash. An `onclick="..."` attribute or a script from another site does not run. The policy travels with the page, so the web app of an older release and one you host yourself keep the policy they were built with. `vercel.json` adds `frame-ancestors`, which a `<meta>` element can't set.

The web app may also run WebAssembly, and connect to any address, because AI servers, sync and the HTTP client go where the user says. It can't use `eval`. The JavaScript of tasks and `.http` files runs in `static/app/task-worker.js`, a worker with its own rules. If you set a policy with `script-src` as a header for `/app/`, allow `'unsafe-eval'` for that file.

The home screen icons in `static/app/icons/` are rendered from `docs/brand/logo/app-icon-glass.svg` (`-maskable` for the two `maskable-*.png`).

## Brand files

These files are copies. Change the original in `docs/brand/` first, then copy it here.

| Here | Original |
| --- | --- |
| `static/css/tokens.css` | `docs/brand/tokens.css` |
| `static/apple-touch-icon.png` | `docs/brand/png/app-icon-1024.png`, at 180 px |
| `static/logo/*.svg` | `docs/brand/logo/` |
| `static/logo/*.png` | `docs/brand/png/` |
| `static/favicon.ico` | `docs/brand/logo/notepadex.ico` |

JetBrains Mono in `static/fonts/` is under the SIL Open Font License; see `static/fonts/OFL.txt`.

## Deployment

Vercel builds the `website` folder with `node build.mjs && bash build-app.sh` and serves `dist/`. In production, `build-app.sh` takes the web app from the release that the website offers (the newest one with macOS packages) (`NotepadEX-<version>-web.zip`, checked against its SHA-256) instead of compiling it: the Release workflow has already built it, and compiling it with full optimization needs more memory than Vercel's build machine has. Previews compile the web app with less optimization. The settings are in `vercel.json`. Only two branches are deployed; `git.deploymentEnabled` in `vercel.json` turns off all others, pull requests included, so that they do not use up Vercel's daily deployments (a build that is skipped with an Ignored Build Step still counts). A push to `main` makes a Preview deployment. The `production` branch, set as the Production Branch in the Vercel project (Settings > Environments > Production), makes the Production deployment. Only the [website workflow](../.github/workflows/website.yml) writes to it: it runs once a release has its macOS packages, or by hand, and takes the newest `main`. The site is served at `https://www.notepadex.com`. The address used in links to the site itself comes from `SITE_URL` if it is set. The build reads `docs/brand`, so the Vercel project must include files outside its root directory, which is the default.
