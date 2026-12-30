# Dropbox sync of the open documents

NotepadEX can keep the documents that are open right now in the user's Dropbox, so that
the open work is there on every device: the desktop program and the web app at
<https://www.notepadex.com/app/>.

- Opening a document uploads it, editing it uploads the new text about a second after the
  last key, closing it **deletes it from Dropbox** and closes it on the other devices.
- Quitting the program, closing the browser or reloading the page is not closing: the
  documents stay in Dropbox and are open again on the next start, here or elsewhere.
- What an open Markdown note embeds is synced with it: [embedded files](#embedded-files).
- Nothing else is uploaded, unless [synced folders](#synced-folders) or
  Settings Sync are used. The app has the "App folder" kind of access:
  it sees `Dropbox/Apps/NotepadEX` and nothing else of the account.
- An untouched, empty "new 1" is not synced.

Turn it on with **Settings > Cloud Sync...** (also in the command palette).

While it is on, a small cloud in the status bar says how it goes: a check mark when everything is up to
date, arrows while something is sent or fetched, a lock while the encryption password is missing, and a
warning when syncing failed or the service ended the link. Point at it for the details and the time of
the last sync; click it to open the Cloud Sync window.

### Pausing

**Pause** in the Cloud Sync window, or in the menu of the status bar's cloud (right-click), stops
syncing on this device without unlinking it; **Resume** goes on at once. It holds for documents,
sessions, settings and synced folders, in every window and after a restart (`sync-paused.json` of the
configuration folder, `localStorage` in the web app). The service is asked for nothing meanwhile.

The windows go on telling the engine what changes (`SyncEngine::set_paused`), so that resuming is like
coming back online: changes are merged, a document closed here leaves the cloud unless another device
changed it meanwhile, and one closed there closes here. End-to-end encryption cannot be changed while
paused. Unlinking ends the pause.

## Sessions

Every window is a session (see `crates/nex-session`), and with sync on, every session that has
documents is in Dropbox too, under the same id.

- **Desktop:** at launch, the first window opens one more window for each session in Dropbox
  that this computer has never had (`notepadex --session <id>`). Sessions it had come back as
  the session code decides (the windows of the last run reopen).
- **Web app** (each browser tab is a window with a session of its own): when Dropbox is linked and holds sessions, a picker
  comes first. It lists each session with its device, age and documents: **Open** one, start a
  **New session**, or **Remove** one (this deletes its documents from Dropbox, after a second
  click). Picking another session than the browser had replaces the tabs; tabs whose text the
  cloud does not have yet come along as new documents, so nothing is lost.
- Closing the last document of a session ends it in Dropbox. Closing or quitting a window
  does not.
- When a window closes, what was typed last is sent after the window is gone, for 15 seconds at
  most. A NotepadEX that is opened meanwhile starts to sync once that is done.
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

### Embedded files

The handwriting, pictures, recordings, videos and other files that an open Markdown note embeds
(`![](img/a.png)`, `![[talk.mp3]]`, `<img>`, `<video>`, `<audio>`) go where the note goes, encrypted
like it when encryption is on.

- **Up to 50 MB each**, whatever the limit for documents is. A bar at the bottom of the window names
  what is not synced; it shows only while cloud sync is linked. **Show** goes to the file in the
  note, **Not Now** closes the bar for these files.
- **Only files in the note's folder or below it.** Whoever wrote a note chooses the names in it, so
  `../a.png`, full paths and links that lead elsewhere are not followed. The bar names them too.
  Hidden files are left out unless they are pictures, recordings or PDFs. A plain link
  (`[report](report.pdf)`) embeds nothing.
- On a device where the note is a file, they are beside it. Where it has none, they are in
  `sync-embedded/<document id>/` of the configuration folder, and saving the note as a file copies
  them beside it. The web app keeps what arrives in memory, and sends only what was changed of it.

| Situation | Result |
| --- | --- |
| Changed on one device | Changed on the others, beside the note too |
| Changed on both | This device's version is sent; the other one opens as "name (conflicted copy)" |
| Handwriting changed elsewhere while it is drawn on here | The strokes of both |
| No longer embedded | Deleted from the cloud; the files on the devices stay |
| The note is closed | They leave the cloud with it; the files on the devices stay |

A round copies them for five seconds and goes on in the next one. A file that fails is tried again
after a minute.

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

## Synced folders

**Settings > Cloud Sync... > Synced Folders** (desktop) keeps whole folders the same on every
device, whether their files are open or not. Closing a file changes nothing there.

- **Add Folder...** puts a folder in the cloud. The other devices list it: **Sync Here...** gets
  it, into an empty folder or a new one of its name.
- **Stop Syncing** ends it on this device. **Remove...** takes it out of the cloud. The files stay
  on the devices either way. Unlinking stops all folders of the device.
- Left out: `.git`, `.hg`, `.svn`, `.jj` and `node_modules` folders, links, what the folder's
  `.gitignore` files name, files over the size limit, and names that some system cannot have
  (`a:b`, `con.txt`, two names that differ only in case). The window lists the files that are not
  synced and why, but for those left out on purpose. Empty folders are not synced.
- Refused: a drive's root, a folder with NotepadEX's settings in it (the link is there), and a
  folder in or around another synced one. At most 50,000 files.

| Situation | Result |
| --- | --- |
| Changed, created or deleted on one side | The same on the other |
| Changed on both, in different lines | Merged |
| Changed on both, in the same lines, or not a text | The version in the cloud keeps the name; this device's is beside it as "name (conflicted copy, device)", on every device |
| Changed on one, deleted on the other | The change wins |
| Joined with files already in the folder | The two are put together; files that differ become conflicted copies |
| The folder is missing (a drive that is not connected) | Nothing is deleted; the window says so |
| All files are gone from the folder | It waits: **Bring Them Back** or **Delete Everywhere** |
| The file is open | The tab takes the new text without a question. Unsaved changes are merged with it; if they cannot be, the usual question comes |

**Older Versions...** lists the versions of each file, deleted ones too: open, compare or restore
one. They are kept on each device for 30 days, at most 50 a file: of texts up to 4 MB at every
sync, of other files before they are replaced or deleted.

A renamed file is a deleted and a new one. One window of a device does the syncing, a hundred
files or five seconds at a time, so that the open documents do not wait.

In the cloud a folder is `/folders/v1/<folder id>/`: `folder.json` (its name) and the files, as
they are, under `files/`. A folder without `folder.json` was removed, and its devices stop syncing
it. On the device: `sync-folders.json` (the list), `sync-folders/<id>.json` (what was last agreed
on) and `sync-versions/<id>/` in the configuration folder.

## End-to-end encryption

**Settings > Cloud Sync... > End-to-End Encryption**, off by default. Turned on, everything sync
stores (documents, sessions, settings, synced folders) is encrypted on the device, contents and
names. Losing the password and every device that has the key loses the cloud copy.

**Keys.** A random 32-byte master key is made on the device. `/encrypted/v1/key.json` has it, locked
with the password in the age format (scrypt, `nex_core::age`), with the state of the encryption and
a MAC of that state. A new password locks the same key again. On the device the key is in
`sync-key.json` of the configuration folder, its secret part in the credential store where there is
one (`NotepadEX` / `cloud-sync-key-<id>`), or encrypted in the browser in the web app (see below).

**Files** are at `/encrypted/v1/` plus the path they would have, with the secret part of the path
sealed (HMAC-SHA256 as synthetic nonce and as key stream, base32, in pieces of 200 characters). Ids
and fixed names stay as they are. Contents are ChaCha20-Poly1305 with a key derived from
HMAC-SHA256 of the content (SIV), so the same content gives the same bytes and the hash the service
reports still tells whether a file changed. The service sees numbers, sizes, times and equal files.
The MAC of a settings file, manifest or `folder.json` covers its path; documents and files of folders
can be swapped for one another by the service. That it withholds files or brings back old ones is
noticed, see below.

**Old and missing files** (`src/newest.rs`, `src/engine/held.rs`). Every device notes the content each
file had last and up to 64 earlier ones (`sync-newest.json` of the configuration folder, or
`localStorage`; hashes only). The devices share a sealed record of their changes,
`/encrypted/v1/changes/v1`, with a number that only grows. A round ends with writing it: right away
after a deletion or a return to an earlier content, otherwise at most every 30 seconds. A file that is
gone without a deletion in the record, or has a content it had before without a newer entry, is held:
the engine does nothing with it. After two minutes `Status::held` reports it, and the user has this
device's version sent (`keep_held`) or accepts the cloud's (`accept_held`), which is recorded for the
other devices. An old record does not replace what a device remembers and is written again;
`Status::record_behind` says when that does not help. Downloads are checked by the hash of the bytes.

Limits: a content nobody has seen counts as new, a change hidden together with its record is not
noticed by a device that saw neither, session manifests are not covered, and new files of synced
folders are not recorded until they change (there can be 50,000). Deletions are remembered for 180
days. Versions before the record existed write none, so what they close or delete is held too.

**Turning on.** `key.json` is written first, with the state `turning_on`: a device that sees it and
has no key syncs nothing until it is given the password. Then every readable file is copied. A new
listing has to show all copies with the right hashes, and the other devices get 30 seconds to notice,
before the readable files are deleted (`folder.json` first, so that older versions stop syncing a
folder instead of deleting its files; a document only at the revision that was copied). Then the state
is `on`. Until then the readable files are the ones that count, so any device with the key can go on
after an interruption. Nothing else is synced meanwhile. **Turning off** is the same the other way
round and deletes `key.json` last.

**When `key.json` disappears**, a device that has the key does not go back to readable files by
itself: it stops and asks.

**Older versions** see documents and folders vanish: tabs without unsaved text close, folders stop
syncing with their files in place. What they upload later is readable. It is left alone and counted,
and **Encrypt Them** takes it in: files that differ from the encrypted one become documents of their
own or conflicted copies.

Sealed names are longer, about 1.6 times plus 26 characters. OneDrive refuses paths over 400
characters, so a deep path in a synced folder can become too long; the window lists such files.

## Layout in Dropbox

One manifest for each session, `/sessions/<session id>/session.json`:

```json
{ "version": 1, "device": "Windows, DESK-1", "updated_ms": 1796771671021,
  "docs": ["5fdfc69f4c6e51aa", "9aa10a323eac9d96"], "active": "5fdfc69f4c6e51aa" }
```

Builds from before sessions ignore it (it is a folder deeper than documents), and documents
that are in no session are taken in by the first session that sees them.

Embedded files are at `/<document id>/.embedded/<path from the note's folder>`. Builds that do not
know them leave them alone, and delete them with the document.

One file for each open document: `/<document id>/<file name>`, with exactly the bytes that
"Save" writes (encoding and byte order mark included). The id (16 hexadecimal digits) is
the same on every device and keeps two documents of the same name apart.

## Code

| Where | What |
| --- | --- |
| `crates/nex-sync` | The engine: OAuth (PKCE), the Dropbox HTTP API, reconciliation. No I/O of its own: HTTP, randomness and the clock come from a `Platform` trait. Tested against a Dropbox in memory (`tests/common`) |
| `crates/nex-sync/src/host` | The two hosts (feature `host`): a worker thread with blocking HTTP on the desktop, `fetch` in the browser, where the application encrypts the link (`Vault`) |
| `crates/nex-sync/src/crypt.rs`, `src/engine/encryption.rs`, `src/store.rs` | End-to-end encryption: keys and formats, turning it on and off, and sealing on the way to the service |
| `crates/nex-sync/src/newest.rs`, `src/engine/held.rs` | Noticing old and missing files with encryption on |
| `crates/notepadex/src/cloud/encryption.rs` | Its part of the Cloud Sync window |
| `crates/nex-sync/src/engine/folders.rs`, `src/host/disk.rs` | Synced folders: the rules, and their files and versions on the disk |
| `crates/nex-sync/src/engine/embedded.rs` | Embedded files: the rules |
| `crates/notepadex/src/cloud/embedded.rs` | Finding them in the notes, showing what arrives, the bar |
| `crates/notepadex/src/cloud/progress.rs` | The progress bar of a sync, and the advice to restart |
| `crates/notepadex/src/cloud/icons.rs` | The icons, cards and headings of the Cloud Sync windows |
| `crates/notepadex/src/cloud/folders.rs` | Synced folders in the Cloud Sync window, open tabs whose file changed, Older Versions |
| `crates/notepadex/src/cloud.rs` | Mirrors the tabs into the engine, applies what arrives, and draws the window |

The link to the account (a refresh token) is stored in the system's credential store on the
desktop: the Windows Credential Manager, the macOS Keychain or the Secret Service (through
`secret-tool`) on Linux, under `NotepadEX` / `cloud-sync-<id>`. The id is in `sync.json` of
the configuration folder (`%APPDATA%\NotepadEX`, `~/.config/notepadex`,
`~/Library/Application Support/NotepadEX`), with the rest of the state. A token that an older
version left in `sync.json` moves at the first start. A new token is in `sync.json`, readable by
the user only, until the credential store has it: a store that does not answer holds up neither the
sign-in nor the sync. Where there is no credential store, or it refuses the token, it stays there. The access
token is only in memory.

The web app encrypts the link and the key of the encryption with AES-256-GCM before they go into
`localStorage`, like the API keys ([AGENT.md](AGENT.md)). What an earlier version left there as plain
text is encrypted at the next start, and the link stays. A browser that can't encrypt keeps them as
plain text, because linking leaves the page and comes back.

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
- The web app does not have synced folders.
- Settings files are not merged: the cloud's copy wins.
- Browsers have no credential store. The web app encrypts the refresh token, but a script that
  runs in its page could still use it.
