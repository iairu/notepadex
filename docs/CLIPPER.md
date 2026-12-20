# Web Clipper

The NotepadEX Web Clipper is a browser extension for Chrome, Edge, Firefox
and other Chromium browsers. It saves a web page, or the part of it you
selected, as a Markdown note in a folder on your computer. The extension's
source is in [`clipper/`](../clipper).

## Set it up

1. In NotepadEX, open **Tools > Integrations > Web Clipper...**.
2. Check **Receive clips from the browser extension**. Pick a folder if you
   don't want the default one, `Documents/NotepadEX/Clippings`. Click
   **Copy** next to the pairing key, then **Save**.
3. Install the extension:
   - **Chrome, Edge, Brave:** open `chrome://extensions`, turn on
     *Developer mode*, click *Load unpacked* and choose the `clipper`
     folder.
   - **Firefox:** open `about:debugging#/runtime/this-firefox`, click
     *Load Temporary Add-on...* and choose `clipper/manifest.json`.
4. Open the extension's options, paste the pairing key and click
   **Test Connection**.

## Clip

- **The toolbar button** (`Alt+Shift+K`) opens a popup where you can change
  the title, choose *Article*, *Whole page* or *Selection*, and add tags.
- **Right-click** a page or a selection: *Clip article*, *Clip whole page*
  or *Clip selection to NotepadEX*.
- **`Alt+Shift+J`** clips at once: the selection if there is one, the
  article otherwise. The button shows ✓ when the note was saved and ! when
  it wasn't (hover over the button to see why).

*Article* keeps the page's main text and leaves out the menus, sidebars and
footer. *Whole page* keeps everything that is visible.

Each clip becomes a new file named after its title. A name that is already
taken gets a number (`Title 2.md`), so no note is ever overwritten. The note
starts with front matter that Obsidian and NotepadEX's notes understand:

```markdown
---
title: "Rust and the Web"
source: "https://example.com/rust-and-the-web"
clipped: 2026-12-20 20:02
tags: [clippings, reading]
---

# Rust and the Web

The page's text, with its headings, lists, links, pictures, code blocks and tables.
```

When **Open each clip once it is saved** is checked, NotepadEX opens the new
note in a tab.

## Security

The receiver runs only while the checkbox is on, and only in the desktop
app. It takes a clip only when all of these hold:

- It listens on `127.0.0.1`, so other computers can't reach it.
- The request's `Host` is this computer, which blocks DNS rebinding.
- The request comes from a browser extension, or from a program with no
  `Origin`. Web pages always send their own origin, so they are refused,
  even before the key is checked.
- It carries the pairing key, a random 256-bit key that you paste into
  the extension. **New Key** replaces it.
- The clip is sent as `application/json`, which no HTML form can send.

Notes are written only inside the clippings folder. The title is cleaned
into a file name, and slashes and `..` can't climb out of the folder.

## The receiver's API

For scripts that want to save notes the same way:

```sh
curl -X POST http://127.0.0.1:39218/clip \
  -H "Authorization: Bearer <pairing key>" \
  -H "Content-Type: application/json" \
  -d '{"title":"A note","url":"https://example.com","markdown":"Some **text**","tags":["inbox"]}'
```

The answer is `201` with `{"path": "<the new file>"}`. `GET /ping` with the
same key answers with the app's version and the clippings folder.
