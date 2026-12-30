# Crashes, power cuts and full disks

What NotepadEX does so that no text is lost, and what it can't do. A [robot](ROBOT.md) tests it: it uses
NotepadEX at random, kills it or [cuts the power](ROBOT.md#power-cuts), and looks for lost text.

## Saving a file

The new content is written to a file next to yours, flushed to the disk, and then takes its
place in one step. If the program is killed, the power goes or the disk is full, your file has
its old content or the new one, never a part of it. Permissions, owner, attributes and links
stay as they were. Once a document counts as saved, its new content is on the disk for good.

Files with hard links, files of another user, files another program holds open and files on
Windows network drives can't be replaced that way. They are written in place, and their new
content is kept in `saves` in the settings folder until the write is done. If the write is cut
short, the next start opens that content as an unsaved document.

If the drive fails while a file is saved (a loose cable, a stick that is pulled out, a drive the system
makes read-only), NotepadEX says so, and the document stays open and unsaved. It counts as saved only once the
drive has confirmed the new content and its name. Your file is not written in place then, so it has its old
content or the new one. Save again when the drive is back. The same goes for the backups of Preferences > Backup
and for a file or folder moved to another drive: the original goes once the drive has the copy.

Files on the Windows desktop are written in place as well, because Windows moves the icon of a
file that was replaced. If their new content can't be kept in `saves` first, they are replaced
and the icon may move. [Huge files](#huge-files) are always replaced.

## Unsaved text

The session holds the text of unsaved documents. It is stored one second after you stop typing,
and at least as often as Preferences > Backup says while you type. If storing takes long (very
large unsaved documents), only the interval from Preferences applies.

It is written while you go on typing, however large the documents are. Closing the window waits until
the latest text is stored.

Each unsaved document has a text file of its own, in `sessions/<session id>` of the settings folder.
Only the texts that changed are written. If one of these files is damaged, the other documents are
not affected, and NotepadEX says which text it couldn't read. If the session's own file
(`sessions/<session id>.json`) is damaged, the unsaved texts open as "recovered 1" and so on.

- If the session can't be stored, for example because the disk is full, the status bar says so
  and NotepadEX tries again every few seconds.
- If the drive with the settings folder comes and goes, the session is written again until all of it is there.
- If another program changed a file while its unsaved text was only in the session, NotepadEX
  asks about it after the restart.
- Saving never undoes another program's change without a question, also after a restart: NotepadEX
  looks at the file right before it writes it, and offers to compare or merge the two texts.
  The web app does this for files it writes in place (Chrome, Edge and other Chromium browsers) and
  for notes in the browser's storage. Other browsers download a new file instead.
- Unsaved changes to password-protected documents are [encrypted with their own password](#password-protected-documents).
- Files too large to load have [their own way](#huge-files).
- The undo steps come back too, see [Undo after a restart](#undo-after-a-restart).
- With the session snapshot turned off in Preferences > Backup, unsaved text isn't kept between
  runs, except in documents [closed without saving](#documents-closed-without-saving).

### Undo after a restart

Undo and Redo go on where they were, in unsaved documents and in saved files. The undo steps are stored with
the session, in `sessions/<session id>/<id>.undo` of the settings folder.

- They hold text you deleted, so they are only stored encrypted, with the key [described below](#encryption).
  Without a credential store, or in a settings folder chosen with `-settingsDir`, they are stored only if you
  set a [master password](#master-password).
- If another program changed a file while NotepadEX was closed, the file opens without them.
- The newest 32 MB of steps of each document are stored. **Preferences > Performance** sets how much is kept
  while NotepadEX runs.
- They are deleted with the document's tab: closing a file forgets its undo steps, as before.
- For a password-protected document they are encrypted with its password, and come back together with its
  unsaved changes. Once it is saved, it has none after a restart.
- Documents that others edited with you and the web app have none after a restart.
- **Preferences > Backup > Keep the undo history of open documents after a restart** turns this off and
  deletes what was stored. So does turning the session snapshot off.

`crates/notepadex/src/undo_history.rs` and `crates/nex-core/src/document/history/stored.rs` have the details.

### Huge files

Files of 512 MB and more stay on the disk while you edit them. Each unsaved change is recorded at once in
`sessions/<session id>/<id>.edits` of the settings folder, and is safe from a power cut about a second later.
After a crash, the next start brings the changes back, still unsaved, with their undo steps. The record holds
only the changes, so it stays small however large the file is. It is deleted when the file is saved or closed.

- The changes fit only the file they were made in. If text was added to its end meanwhile, they still
  fit. If another program changed it otherwise, NotepadEX says so, opens what you had put in as a new document
  and keeps the record as `<id>.edits.damaged`.
- If the file isn't there, for example on a drive that is not connected, the changes are kept until a start at
  which it is.
- Closing NotepadEX still asks whether to save a huge file.
- Undoing a change after you saved brings back text that is in no file any more. Up to 1 GB of it is recorded.
  Above that, and when the disk is full, the status bar says that the changes are not kept.
- Nothing is recorded with the session snapshot turned off, or with `-nosession`.

`crates/notepadex/src/huge_view/kept.rs` and `crates/nex-core/src/huge/edits.rs` have the details.

### Password-protected documents

The session keeps their unsaved text as an age file made with the password of the document, so its plain text
never reaches the disk. That is also so without a credential store and with `-settingsDir`. Where NotepadEX
[encrypts the session](#encryption), it is encrypted a second time.

- The next start asks for the password. **Later** leaves the changes stored: the next start asks again, and so does
  **File > Password Protection > Unlock Unsaved Changes**, or opening the file. **Delete Changes** gives them up.
- If you changed the password and did not save yet, the changes open with the new one. The file still has the old one.
- Without the password, the changes can't be read by anyone. Delete them and the file as it was saved last opens.
- Closing NotepadEX doesn't ask about them, as with other documents.
- The first time a document's changes are stored takes about a second, in the background.
- If the session itself is damaged, they come back as "recovered 1" and so on, and also ask for their password.
- The web app keeps them the same way, and asks for the password when the page is loaded again.

`crates/notepadex/src/encryption.rs` has the details.

### Tabs of the web app

Each browser tab keeps its own documents in the browser's IndexedDB, so tabs don't replace each other's.

- **Reloading a tab** brings back its own documents.
- **Opening a new tab** brings back the documents of tabs you closed. If you closed several, they all
  come back in that tab. When two of them had different text for the same file, the second opens as a
  document without a file.
- **If a tab disappeared without being closed**, for example after a crash, a new tab brings back its
  documents once no other NotepadEX tab is open.
- **In a browser without Web Locks** (Safari before 15.4), NotepadEX can't tell which tabs are open. A new
  tab then also takes over a tab that stored nothing for ten minutes.

### Documents closed without saving

When you close a document and answer **No** to "Save file?", its text stays for 7 days. **File > Restore
Recent Closed File** (`Ctrl+Shift+T`) brings back what you closed last, with the changes you didn't save.
**File > Closed Without Saving** lists all of them, and its **Delete All** deletes them at once.

Each document is a file in `closed` in the settings folder of this computer. The text and the document's
name are encrypted with the key described below. The file is deleted once the document is open again and
stored in the session, saved or closed.

- At most 50 documents and 200 MB are kept. The oldest go first.
- Text that can't be encrypted (no credential store, or a settings folder chosen with `-settingsDir`,
  and no [master password](#master-password)) is not written to the disk. Such a document can come back until you close the window. The same goes for
  the web app, until you leave the page, and for windows started with `-nosession`.
- Password-protected documents and files too large to load are not kept.
- If the file is open again, the unsaved text opens beside it as a document of its own.
- **Preferences > Backup > Keep documents closed without saving** turns this off. Documents that were
  kept before stay until their 7 days are over or you delete them.

### Encryption

The texts are encrypted (XChaCha20-Poly1305), as `<text>.sealed` in the session's folder. The keys are
in the Windows Credential Manager, the macOS Keychain or the Secret Service on Linux; `keys/text-key`
in the settings folder names the one in use. No key is ever replaced or deleted, and every file names
its own. The records of [huge files](#huge-files), changed Excel workbooks that are in no file yet
(`workbooks`) and the list of channels (`channels.sealed`) are encrypted the same way. `crates/notepadex/src/vault.rs` has the details.

- Text stored by an earlier version stays readable and is encrypted when it is stored again.
- Without a credential store, or when it doesn't answer within 30 seconds, new text is stored
  unencrypted, as before. So is text in a settings folder chosen with `-settingsDir`, which may
  be moved to another computer. A [master password](#master-password) covers both.
- If the key of a session can't be read, the session is left as it is and NotepadEX goes on with a
  new one, and says so. The session opens at the next start at which the key can be read.
- An earlier version can't read encrypted text. It leaves the files, and the text comes back as
  "recovered 1" and so on when a newer version opens the session.
- The key is only on this computer. A copy of the settings folder on another one doesn't open the
  text. A [backup](BACKUP.md) brings the key along, so use that to move.
- Texts in `recovered` and `saves`, which are there to be opened by hand or for a moment only, are not
  encrypted, nor are file names.

### Master password

**Preferences > Backup > Master Password...** sets a password that NotepadEX asks for at each start. All that
the list above encrypts is then encrypted with keys that only this password opens, whatever the computer:
also without a credential store, and in a settings folder chosen with `-settingsDir`, on every computer the
folder goes to. The passwords and keys of settings are encrypted the same way, and so is `apiKeys.json`
where there is no credential store.

- The keys are in `keys/master-password`, an age file in JSON (scrypt, 2^18), with a second copy beside it.
  The password itself is stored nowhere.
- Setting it encrypts at once what is stored unencrypted. Only undo data of earlier replacements and
  workbooks kept before stay as they are, until their 30 and 90 days are over.
- **Continue Without It** at the start leaves the last session closed. Unsaved text and passwords are not
  stored in that run, instead of being stored unencrypted.
- Windows that NotepadEX opens itself get the keys from the window that opens them. A window that was open
  when another one set the password asks for it.
- After **Remove**, new text is stored as it would be without a master password. The older keys go to the
  credential store, or without one into files in `keys` that only you can read.
- A forgotten password can't be recovered. **Forgot the password?** starts over: the session opens without
  the texts that can't be read, and the encrypted files are kept.
- A [backup](BACKUP.md) and a restore need the master password entered. The backup opens with its own
  password. On a computer with a master password, the keys that a restore brings are kept behind it. Text that
  the backup has unencrypted stays so until it is stored again.
- A copy of the settings folder made before the password was changed still opens with the old one.
- The key of the MCP server is not covered without a credential store, because assistants connect
  while nobody can enter a password. Neither are the terminals that come back after a restart.
- The web app has no master password.

#### Lock

With a master password that was entered, all windows lock after 10 minutes without a key or the mouse, or with
**File > Lock NotepadEX** (Ctrl+Shift+F12). The time is set beside the master password, or with `lock` in
`settings.json`. A locked window draws the password field and nothing else.

- Agents, tasks, sync, sessions and shared documents go on. Their questions wait.
- Quick Note does not open, reminders come without the text of the task, the Live Preview pauses, and the MCP
  server refuses. Files with Automatic Saving are saved as it locks.
- Quitting stores unsaved text in the session, encrypted. Where the session cannot keep it, NotepadEX stays open.

**In memory.** While it is locked, the keys are not in the memory of NotepadEX, and the documents are encrypted
there. A program that reads that memory, or the swap file, does not find them.

- Each document is encrypted with a key of its own, as soon as the session has stored it. Its undo steps and
  its password are encrypted with it. The master password brings all of it back.
- What is stored while NotepadEX is locked is encrypted with one key made for that. It opens nothing that was
  stored before, and is itself kept behind the master password.
- What goes on has only what it needs: agents the key of their provider, sync the key of the cloud folder, a
  shared document or channel the key of its session.
- Memory that is freed during the lock is overwritten. Keys are overwritten after use at any time, and kept out
  of the swap file where the system allows it.

These stay readable during the lock:

- Shared documents, documents in the project of an agent at work, notebooks with a running kernel, and documents
  that are being saved or sent to the cloud. They are encrypted once that is over.
- Unsaved text that the session does not store (**Preferences > Backup**, or `-nosession`). There is no other copy
  of it.
- Huge files, of which only the part on screen is in memory, the lines of the log viewer, and what panels show:
  search results, terminals, and the chat with an agent and the changes it made.
- What other programs have, such as language servers, and what NotepadEX freed before it was locked. That may
  also be in the swap file already.
- API keys in the system's credential store. A program that runs as the same user can ask the store for them.

`crates/notepadex/src/away.rs` and `crates/notepadex/src/vault.rs` have the details,
`crates/notepadex/src/master_password.rs` and `crates/nex-core/src/master.rs` those of the password.

## Replace in Files

What takes back a replacement (Replace in Files or Projects, Structural Replace, links that follow a renamed
file) is kept in `replacements` in the settings folder, so its undo also works after a restart or a crash.
Each replacement has one file there. What takes back the changes of a file is written before the file is
changed, so a crash in the middle leaves a way back. The next start then says that the replacement was cut short.

- The last 20 replacements are kept, for 30 days. One that was undone is removed.
- They are encrypted with the key of unsaved text, and stored unencrypted where that is.
- Changes to password-protected documents are not kept. Changes to documents that are in no file are kept only
  while the session snapshot is on.
- A file that was changed after the replacement is left out of the undo.
- After a power cut, each file has its old content or the new one, and what was changed can be undone. The
  last files changed may have their old content.
- The web app keeps nothing after its page is closed.

`crates/notepadex/src/undo_log/mod.rs` has the details.

## Settings

NotepadEX keeps good copies of `config.xml` (Preferences and the View menu), `shortcuts.xml` (shortcuts,
macros and Run commands), the Style Configurator's changes, `settings.json` and the same files of each
[profile](PROFILES.md). They are in `good-copies` in the settings folder of this computer, also when
Preferences > Cloud & Link keeps the settings elsewhere. There is one copy for each day a file changed
on, and the last five are kept.

- **A damaged file** is replaced with its newest copy at the next start, or when NotepadEX next reads or
  writes it. A message says so. What was in the damaged file is kept beside the copies as
  `damaged-....xml`. Without a copy, the defaults apply.
- **A mistake made while editing `config.xml` or `shortcuts.xml` by hand** counts as damage if the file
  is no longer valid XML. The message names your version, so you can correct it and put it back.
- **A mistake in `settings.json`** does not. NotepadEX says what is wrong and leaves the file to you. It
  restores the file only if it has bytes that are not text.
- **A settings folder that does not answer**, because it is on a network drive that is away, holds up the
  start for five seconds at most. NotepadEX then uses the settings of this computer until it is closed,
  and says so. Which folder you chose stays.
- **A file that can't be read for a moment**, because another program holds it or a network drive is
  away, is never overwritten. The newest copy applies until then, and changed preferences are written as
  soon as the file can be read again.
- **Deleting a file** resets those settings, as before. No copy is restored.

To go back to an earlier day yourself, close NotepadEX and copy that day's file over the one in the
settings folder. The copies of `config.xml` leave out the GitHub token and the webhook address of
Preferences > Integrations.

**In the web app** the settings are in the browser's `localStorage` and the copies in its IndexedDB,
which browsers store separately. Damaged settings are replaced in the same way, and the damaged text
opens as a new document. If the browser loses the whole `localStorage`, all copied settings come back.
Clearing the site's data in the browser removes both.

## When a part of NotepadEX fails

An error in a panel, a dialog, a command or the editor of one tab stops only that part. After
three errors in a row a panel shows a **Try Again** button. If the whole window keeps failing,
NotepadEX stores the session and starts again. Unsaved text the session doesn't keep goes to the
`recovered` folder in the settings folder.

Notepad++ plugins (Windows) run in processes of their own, so one that crashes doesn't end NotepadEX.
NotepadEX says so and goes on without the plugin until the next start. Typing doesn't wait for them:
a slow plugin hears of the changes later, in their order. When a plugin does nothing for 10 seconds
while NotepadEX needs an answer from it, NotepadEX asks whether to stop it.

A plugin that [runs inside NotepadEX](#plugins-that-run-inside) still ends it with a crash, and
holds up typing while it is busy. After a crash the next start leaves that plugin out, so that it can't
end NotepadEX again, and the Crash Reports window names it. **Load It Again** there, or **Activate** in
Plugins Admin > Installed, brings it back at the start after that. So does an update of the plugin.

The plugin is recognized by the code that failed or, when nothing else is known, by being the one
NotepadEX was running when it ended. Ending NotepadEX in the Task Manager while a plugin runs or
shows its dialog therefore leaves that plugin out too.

### Plugins that run inside

Some things only work inside NotepadEX. These plugins run there:

- HexEditor, which takes the place of the editor.
- Plugins that exchange messages with each other (`NPPM_MSGTOPLUGIN`), take over the messages of the
  main window or show a window of their own in it. NotepadEX notices this while the plugin runs, asks
  you to restart, and runs it inside from then on.
- Plugins you choose **Run Inside** for in Plugins Admin > Installed. Try this when a plugin misses
  something. It also helps a plugin that is slow with large documents, because each message from
  another process takes longer.

**Run Separately** in the same place, or **Run It Separately** in the Crash Reports window, gives a
plugin a process of its own again. NotepadEX keeps to your choice. Each choice takes effect at the next
start.

### Limited plugins

A plugin in a process of its own can also be [limited](AGENT.md#notepad-plugins) to the workspace and the
plugins' folders. NotepadEX does not move a limited plugin inside by itself, because nothing limits it there.
It says so, and **Run Inside** is up to you. A plugin inside is never limited.

## When NotepadEX crashes

A fault in a graphics driver, in a plugin that runs inside NotepadEX or in NotepadEX itself ends the program at
once. NotepadEX then starts again by itself, with the same session, and the Crash Reports window names the likely
cause: the graphics driver and its maker, the plugin, NotepadEX, memory that ran out, a drive that is gone, or
another file.

- **It restarts once.** If the restarted NotepadEX crashes too within 30 minutes, it stays closed. A message
  names the likely cause and asks whether to open it again. After an OpenGL driver crashed twice on Windows, it
  opens with DirectX when you answer **Yes**, and after a DirectX driver did, without the graphics card. The same limit counts for a window that keeps failing.
- **A graphics card or method chosen in Preferences > Graphics** is given up when its driver ends NotepadEX, or
  when a start with it fails: the next start is Automatic, and says so.
- **A crash in the first 20 seconds** leads to the question [below](#when-notepadex-doesnt-start), which also
  offers a safe start.
- **Quitting, the Task Manager, `kill`, signing out and shutting down** are no crashes. Neither is a fault after
  you closed the window: that leaves a report and nothing else.
- Each window is watched and restarted for itself.
- Windows without a session (`-nosession`, `--wait`, `-safeStart`) are not restarted.
- With a master password, the restarted NotepadEX asks for it.
- Some drivers end the program without a fault, with an exit code like that of the Task Manager. That can't be
  told apart, so NotepadEX doesn't restart then.
- On Linux the message needs `zenity` or a desktop portal. Without them NotepadEX just stays closed.

For this, a second `notepadex` process waits for each window's process to end, and ends with it. It has no window
and does nothing else. `crates/notepadex/src/relaunch/mod.rs` has the details.

## When the graphics driver is reset

A driver update, a driver that stops answering or a graphics card that is taken away ends everything drawn with
it. NotepadEX notices it, draws its windows anew and goes on: documents, undo, terminals and running programs are
not touched. The window may stand still for a moment, for as long as the driver takes to come back.

- **If the driver is not back after 20 seconds**, or is reset five times within a minute, NotepadEX saves the
  session and starts again with it. Terminals and programs running in them end then. What you
  typed while the window stood still may be missing.
- **OpenGL drivers** must say when they were reset. With one that does not, NotepadEX
  notices it only once drawing fails.
- **A graphics card or driver chosen** in Preferences > Graphics that is reset over and over goes back to
  Automatic with that start.
- Crashes inside the driver end the program: see [above](#when-notepadex-crashes).

`crates/notepadex/vendor/eframe/NOTEPADEX.md` and `crates/notepadex/src/textures.rs` have the details.

## When NotepadEX doesn't start

A start counts as failed when NotepadEX crashes, or hangs until you end it, within the first 20 seconds.
The next time you open NotepadEX, it asks what to do before it loads anything:

- **Start Safely** leaves out Notepad++ plugins, NotepadEX plugins, startup scripts, Zed extensions and
  the last session. Nothing is deleted. The session and its unsaved text open at the next normal
  start. A safe start has no session of its own, so save what you write there. Its **Safe Start** window
  has a **Restart Normally** button.
- **Return to v...** appears when NotepadEX was updated and the new version hasn't started well yet. The
  version you leave isn't installed again automatically. **? > Update NotepadEX** still offers it.
- **Start Normally** tries again with everything.

On Windows the box has the system's own buttons, and its text says what each one does. On Linux it needs
`zenity`. Without it, NotepadEX starts safely without asking.

`notepadex -safeStart` starts safely at any time.

How the previous version comes back depends on how NotepadEX was installed:

| Installed with | What happens |
|---|---|
| Windows `.zip`, macOS, Linux `.tar.gz`, AppImage | The files of the previous version are kept until the new one has run for 20 seconds. They are put back at once, without the internet. |
| Windows installer, `.deb` | NotepadEX starts safely, downloads the previous version and installs it after you quit. Both versions need this feature. |

## Crash reports

Every failure leaves a report in `crashes` in the settings folder: the version, the system, what
failed, the last command numbers and the call stack. Quoted text is taken out of error messages,
so a report has no text of your documents. The last 20 are kept, and the last 10 of
[freezes](#when-the-window-hangs).

**? > Crash Reports...** lists them. **Report on GitHub...** opens a new issue in the browser with
the version and system filled in, and the folder with the report, which you can attach.
**Count This Crash** tells the developer that it happened, without an account or a text to write. One
press sends the version, the system and the failing function (or its place in the source) to
notepadex.com, and nothing else. The window shows that line before you press. Each report is counted
once.

NotepadEX never sends a report itself.

## When memory runs out

The system stops a program, or refuses it memory, when the computer has none left. NotepadEX looks at
the free memory every few seconds and frees its own before that, in two steps:

- **Getting short** (less than an eighth of the memory is free, 2 GB at the most): a tab sleeps after a
  minute out of sight, not after ten. The models of the built-in AI, dictation and text recognition
  are let go of unless they are in use, and so are pictures and diagrams of previews that are not on
  screen.
- **Almost out** (less than a sixteenth, 1 GB at the most): all tabs out of sight sleep at once, also
  with `"sleep_tabs_after": 0`, and the rules of the grammar checker are let go of. If memory is still
  short two seconds later, the largest [helper program](LANGUAGE_SERVERS.md) is stopped, if it is
  large enough to matter.

On computers with little memory the limits are 512 MB and 256 MB, or a quarter of the memory if that is less.

Nothing is lost by it. The text of a sleeping tab is packed in memory, with its undo steps, and is back
when the tab is shown. A tab with unsaved changes keeps its text as it is, unless the computer is almost
out of memory and the text is 1 MB or more: then it is packed as well. It still counts as unsaved, and
the session on the disk has it as before.

## When the window hangs

If NotepadEX is busy for more than a second and doesn't answer, it writes a freeze report into
the same folder while it hangs:

- **Place:** the function of NotepadEX that it hung in, with its source file and line.
- **Call stack:** how it got there, down to the system's function that it waits for, if it waits. The stack is
  read four times a second, so work that goes on is told from a single slow call.
- Which part was busy (a command, opening a file, a plugin) and for how long, the last command numbers, how many
  documents are open and how long the active one is.

It has no names or text of documents.

- If the window answers again after three seconds or more, the status bar says so, once in a run. Shorter
  freezes are only listed in **? > Crash Reports...**.
- If you end the program while it hangs, the next start shows the report.
- Closing counts too, until the window is gone. NotepadEX then waits for programs it started, such as language
  servers. That leaves a report only after 10 seconds.
- On Linux the stack can't be read while the system itself is stuck, for example in a network drive that is gone.
  The report then says "Place: not known".

Open and Save dialogs, message boxes and the dialogs of plugins don't count, nor does the time the
computer sleeps. At most three such reports are written in a run, one for each thing that hangs.
The web app has none.

## For developers

`NOTEPADEX_FAULT=access@25` crashes NotepadEX 25 seconds after the launch by reading a bad address, `abort@25` by
giving up as the C library does. `access*@25` crashes the restarted NotepadEX too. `installer/test/real_app.py`
uses these.

`NOTEPADEX_PANIC=terminal,command` makes those parts fail each time they run. `editor*` matches
every part whose name begins with `editor`, and `window@30` fails 30 seconds after the launch.

`NOTEPADEX_FREEZE=command:6` makes that part take six seconds, the first time it runs. `closing:6` does so
when NotepadEX closes, `storing:6` while the session is stored after the window is gone, and `working:6` before
the plugins end and the last changes are synced (`crates/notepadex/src/leaving.rs`).

The packages have no debug information. `nex-names` (crates/nex-profile) puts a compressed table of the functions
and lines behind the program when they are made, or on macOS into the application's `Resources`. A program you
built yourself has them anyway. Without either, a report has addresses such as `notepadex.exe+0x1a2b3c`.
