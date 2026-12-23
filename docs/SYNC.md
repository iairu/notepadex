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

## Sessions

Every window is a session (see `crates/nex-session`), and with sync on, every session that has
documents is in Dropbox too, under the same id.

- **Desktop:** at launch, the first window opens one more window for each session in Dropbox
  that this computer has never had (`notepadex --session <id>`). Sessions it had come back as
  the session code decides (the windows of the last run reopen).
- **Web app** (one window, as on a phone): when Dropbox is linked and holds sessions, a picker
  comes first. It lists each session with its device, age and documents: **Open** one, start a
  **New session**, or **Remove** one (this deletes its documents from Dropbox, after a second
  click). Picking another session than the browser had replaces the tabs; tabs whose text the
  cloud does not have yet come along as new documents, so nothing is lost.
- Closing the last document of a session ends it in Dropbox. Closing or quitting a window
  does not.
- Two devices can show the same session at once; what either opens appears on the other.



| Situation | Result |
| --- | --- |
| Another device opens / edits / renames a document | A tab opens / its text changes (as one undo step, the caret stays on its text) / its name changes |
| Another device closes a document | The tab closes. If it has changes not saved to a file on this device, the tab stays and is no longer synced until it is edited |
| The same document is edited on two devices before they sync, in different lines | Both edits are in the text, on both devices |
| The same, in the same lines (or both insert at the same place) | Nothing is lost: the device that syncs second keeps its text and gets the other one as a tab "name (conflicted copy)" |
| One device closes a document, another has edits that were not synced yet | The edits win: the document is back in Dropbox |
| Offline | Work goes on; everything is sent on the next successful sync |
| A document comes from a file of this device (desktop) | The other devices get it as a document without a file. Their edits arrive in the tab here and are written to the file when it is saved |

Documents larger than 32 MB stay on the device.

### Merging

`merge_text` (`crates/nex-sync/src/merge.rs`) is a three-way merge by lines of the bytes, so
encodings and line endings stay as they are. It refuses (and the conflicted copy is made)
when both sides changed the same line or inserted at the same place, when the three versions
do not have the same encoding, for binary files, and over 4 MB.

It needs the content both sides last agreed on. The engine keeps it in memory, and the
desktop host also in `sync-base/<document id>` of the configuration folder (readable by the
user only), so that edits made while NotepadEX was closed merge too. The copy goes when the
document is closed or the account unlinked. The web app keeps none between visits: edits
made on both sides that far apart end in a conflicted copy.

An arriving change may find a tab the user went on typing in: `Action::Update` carries the
content it replaces, and the window merges the typing with what arrived in the same way.

### Noticing changes

Dropbox answers a long poll (`list_folder/longpoll`) as soon as something in the folder
changes, and a sync follows at once; the check every 8 seconds stays for networks that block
it. Google Drive and OneDrive have nothing like it for a program without a server: they are
checked every 3 seconds while the window has the focus, and every 8 seconds otherwise.

## Layout in Dropbox

One manifest for each session, `/sessions/<session id>/session.json`:

```json
{ "version": 1, "device": "Windows, DESK-1", "updated_ms": 1796771671021,
  "docs": ["5fdfc69f4c6e51aa", "9aa10a323eac9d96"], "active": "5fdfc69f4c6e51aa" }
```

Builds from before sessions ignore it (it is a folder deeper than documents), and documents
that are in no session are taken in by the first session that sees them.

One file for each open document: `/<document id>/<file name>`, with exactly the bytes that
"Save" writes (encoding and byte order mark included). The id (16 hexadecimal digits) is
the same on every device and keeps two documents of the same name apart.

## Code

| Where | What |
| --- | --- |
| `crates/nex-sync` | The engine: OAuth (PKCE), the Dropbox HTTP API, reconciliation. No I/O of its own: HTTP, randomness and the clock come from a `Platform` trait. Tested against a Dropbox in memory (`tests/common`) |
| `crates/nex-sync/src/host` | The two hosts (feature `host`): a worker thread with blocking HTTP on the desktop, `fetch` and `localStorage` in the browser |
| `crates/notepadex/src/cloud.rs` | Mirrors the tabs into the engine, applies what arrives, and draws the window |

The link to the account (a refresh token) is stored in the system's credential store on the
desktop: the Windows Credential Manager, the macOS Keychain or the Secret Service (through
`secret-tool`) on Linux, under `NotepadEX` / `cloud-sync-<id>`. The id is in `sync.json` of
the configuration folder (`%APPDATA%\NotepadEX`, `~/.config/notepadex`,
`~/Library/Application Support/NotepadEX`), with the rest of the state. A token that an older
version left in `sync.json` moves at the first start. Where there is no credential store, or
it refuses the token, the token stays in `sync.json`, readable by the user only. The access
token is only in memory. In the browser the link is in `localStorage`.

## The Dropbox app

Sync needs an app registered at <https://www.dropbox.com/developers/apps>:

1. Create app: **Scoped access**, **App folder**, name `NotepadEX`.
2. Permissions: `files.metadata.read`, `files.content.read`, `files.content.write`.
3. Redirect URIs, exactly: `https://www.notepadex.com/app/` and `http://127.0.0.1:48735/`.
4. Leave "Allow public clients (Implicit Grant & PKCE)" allowed.

The **app key** (not the secret, which is not used) is `DEFAULT_APP_KEY` in `cloud.rs`. It
is public by design. Another app can be used by setting the environment variable
`NOTEPADEX_DROPBOX_APP_KEY` when building (desktop and `website/build-app.sh`) or, on the
desktop, when running.

### The 500-user limit and users' own apps

An app in **development** status links at most 500 Dropbox accounts in all. Once 50 have
linked, Dropbox gives two weeks to apply for **production** status; without it, new links
are frozen. Production status removes the limit. To apply, the app needs an icon (Branding
tab), must follow the [developer guide](https://www.dropbox.com/developers/reference/developer-guide)
(branding guidelines included) and the [developer terms](https://www.dropbox.com/developers/terms),
and keeps its name for good.

So that the limit never stops anyone, every user can link with an app of their own:
**Settings > Dropbox Sync... > Your own Dropbox app** (desktop and web app) walks through
creating one (steps 1 to 4 above, under a name without "Dropbox") and takes its app key.
The key is kept in `dropbox-app-key.json` of the configuration folder, or in
`localStorage` (`notepadex.dropbox-app-key.v1`) in the web app; "Use the built-in app" goes
back to `DEFAULT_APP_KEY`. Which key is used, first match wins:
`NOTEPADEX_DROPBOX_APP_KEY` at run time (desktop), the user's own app, the build-time
`NOTEPADEX_DROPBOX_APP_KEY`, `DEFAULT_APP_KEY`.

A link belongs to the app it was made with (its tokens refresh only with that key, and
each app has its own folder, `Apps/<app name>`), so the key can only be changed while
unlinked, and `SyncEngine::set_app_key` drops any link or authorization in progress. Every
device that should share documents needs the same key. Nothing in the developer terms
forbids this, and Dropbox staff advise that people who build their own copy of an
open-source app register their own key.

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

- Two devices typing in the same line at the same moment end in a conflicted copy.
- Settings files are not merged: the cloud's copy wins.
- The web app keeps the refresh token in `localStorage`; browsers have no credential store
  for it.
