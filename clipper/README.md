# NotepadEX Web Clipper

A Chrome and Firefox extension (Manifest V3) that saves a web page, or the
selection on it, as a Markdown note through NotepadEX.

See [docs/CLIPPER.md](../docs/CLIPPER.md) for how to set it up and how it
keeps other sites out.

| File | What it does |
| --- | --- |
| `manifest.json` | One manifest for both browsers: a service worker in Chrome, an event page in Firefox 121 and later. |
| `background.js` | Context menu, shortcuts, and the request to NotepadEX at `http://127.0.0.1:<port>/clip`. |
| `markdown.js` | Injected into the tab only when you clip. Finds the article and turns the DOM into Markdown. |
| `popup.*` | The toolbar popup: title, what to save, tags. |
| `options.*` | The pairing key, the port and default tags. |

The extension asks for `activeTab` and `scripting`, so it can read a page
only after you click, use the menu or press the shortcut. It asks for
`http://127.0.0.1/*` to reach NotepadEX, and for `storage` and
`contextMenus`. It has no other host access and doesn't send data anywhere
else.

To make a zip for a store or for Firefox's `about:addons`, zip the contents
of this folder with `manifest.json` at the top.
