# NotepadEX website

The source of the NotepadEX website, deployed on Vercel as the project `notepadex`.

The pages and the menu follow the layout of the Notepad++ website: Home, Download, News, Online Help, Resources, RSS, Donate and Author, with the logo, the current version and the menu in a column on the left. The text is written for NotepadEX. The look follows the [brand book](../docs/brand/README.md).

## Build

You need Node 20 or later. There are no dependencies to install.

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
| Add a release | Add `content/downloads/v<version>.html` with a `date:` line. It appears in the Downloads list and the RSS feed, and the newest stable version becomes the "Current version" in the menu column. |

Each content file starts with `key: value` lines (`title`, `summary`, and `date` for a release), then a line with `---`, then the HTML of the page body. In the body, `{{repo}}` is the address of the GitHub repository and, in a release, `{{version}}` is the version number.

A release page follows this outline:

```html
title: Download NotepadEX v0.1.0
date: 2027-01-31
summary: The first Windows release.
---
<h3 class="heading">Download x64</h3>
<ul>
  <li><a href="{{repo}}/releases/download/v{{version}}/NotepadEX-{{version}}-x64.zip">Portable (zip)</a></li>
  <li><a href="{{repo}}/releases/download/v{{version}}/NotepadEX-{{version}}-x64.zip.sha256">SHA-256 digest</a></li>
</ul>
<h3 class="heading">Download source code</h3>
<p><a href="{{repo}}/releases/tag/v{{version}}">Source code on GitHub</a></p>
<h3 class="heading">New features and bug fixes</h3>
<ol>
  <li>Add: ...</li>
  <li>Fix: ...</li>
</ol>
```

## Brand files

These files are copies. Change the original in `docs/brand/` first, then copy it here.

| Here | Original |
| --- | --- |
| `static/css/tokens.css` | `docs/brand/tokens.css` |
| `static/logo/*.svg` | `docs/brand/logo/` |
| `static/logo/*.png` | `docs/brand/png/` |
| `static/favicon.ico` | `docs/brand/logo/notepadex.ico` |

JetBrains Mono in `static/fonts/` is under the SIL Open Font License; see `static/fonts/OFL.txt`.

## Deployment

Vercel builds the `website` folder with `node build.mjs` and serves `dist/`. The settings are in `vercel.json`. The address used in the RSS feed and the sitemap comes from `SITE_URL` if it is set, otherwise from the production address of the Vercel project.
