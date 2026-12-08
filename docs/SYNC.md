# Dropbox sync of the open documents

NotepadEX can keep the documents that are open right now in the user's Dropbox, so that
the open work is there on every device: the desktop program and the web app at
<https://www.notepadex.com/app/>.

- Opening a document uploads it, editing it uploads the new text about a second after the
  last key, closing it **deletes it from Dropbox** and closes it on the other devices.
- Quitting the program, closing the browser or reloading the page is not closing: the
  documents stay in Dropbox and are open again on the next start, here or elsewhere.
- Nothing but the open documents is uploaded. The app has the "App folder" kind of access:
  it sees `Dropbox/Apps/NotepadEX` and nothing else of the account.
- An untouched, empty "new 1" is not synced.

Turn it on with **Settings > Dropbox Sync...** (also in the command palette).

## What happens when

| Situation | Result |
| --- | --- |
| Another device opens / edits / renames a document | A tab opens / its text changes (as one undo step, the caret stays on its text) / its name changes |
| Another device closes a document | The tab closes. If it has changes not saved to a file on this device, the tab stays and is no longer synced until it is edited |
| The same document is edited on two devices before they sync | Nothing is lost: the device that syncs second keeps its text and gets the other one as a tab "name (conflicted copy)" |
| One device closes a document, another has edits that were not synced yet | The edits win: the document is back in Dropbox |
| Offline | Work goes on; everything is sent on the next successful sync |
| A document comes from a file of this device (desktop) | The other devices get it as a document without a file. Their edits arrive in the tab here and are written to the file when it is saved |

Documents larger than 32 MB stay on the device.

## Layout in Dropbox

One file for each open document: `/<document id>/<file name>`, with exactly the bytes that
"Save" writes (encoding and byte order mark included). The id (16 hexadecimal digits) is
the same on every device and keeps two documents of the same name apart.

## Code

| Where | What |
| --- | --- |
| `crates/nex-sync` | The engine: OAuth (PKCE), the Dropbox HTTP API, reconciliation. No I/O of its own: HTTP, randomness and the clock come from a `Platform` trait. Tested against a Dropbox in memory (`tests/common`) |
| `crates/nex-sync/src/host` | The two hosts (feature `host`): a worker thread with blocking HTTP on the desktop, `fetch` and `localStorage` in the browser |
| `crates/notepadex/src/cloud.rs` | Mirrors the tabs into the engine, applies what arrives, and draws the window |

The link to the account (a refresh token) is stored in `sync.json` in the configuration
folder (`%APPDATA%\NotepadEX`, `~/.config/notepadex`, `~/Library/Application
Support/NotepadEX`), readable by the user only, and in `localStorage` in the browser.

## The Dropbox app

Sync needs an app registered at <https://www.dropbox.com/developers/apps>:

1. Create app: **Scoped access**, **App folder**, name `NotepadEX`.
2. Permissions: `files.metadata.read`, `files.content.read`, `files.content.write`.
3. Redirect URIs, exactly: `https://www.notepadex.com/app/` and `http://127.0.0.1:48735/`.
4. Leave "Allow public clients (Implicit Grant & PKCE)" allowed.

The **app key** (not the secret, which is not used) is `DEFAULT_APP_KEY` in `cloud.rs`. It
is public by design. Another app can be used by setting the environment variable
`NOTEPADEX_DROPBOX_APP_KEY` when building (desktop and `website/build-app.sh`) or, on the
desktop, when running. Until Dropbox has approved the app for production, only the app's
owner and invited testers can link.

## Trying it without an account

```sh
cargo run -p nex-sync --example fake_dropbox -- 48999
NOTEPADEX_DROPBOX_TEST_SERVER=http://127.0.0.1:48999 NOTEPADEX_DROPBOX_APP_KEY=app-key cargo run -p notepadex
```

Debug builds only. The fake accepts the access token `access0`, so the link can be
written by hand, into `sync.json` of the configuration folder:

```json
{"tokens":{"access_token":"access0","expires_at_ms":99999999999999,"refresh_token":"REFRESH","account_id":""},"pending_auth":null}
```

Give each instance its own `XDG_CONFIG_HOME` to play two devices.

## Not there yet

- Changes of other devices are fetched every 8 seconds; Dropbox's long poll would make
  that immediate.
- Two devices typing in the same document at the same moment end in a conflicted copy;
  there is no merging of the text.
- On the desktop the refresh token is in a file, not in the system's keychain.
