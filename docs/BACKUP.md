# Backup and moving to a new computer

**Settings > Back Up NotepadEX...** writes what NotepadEX keeps for you to one `.nexbackup` file,
encrypted with a password. **Settings > Restore a Backup...** brings it back, on the same computer or on
another one. **Settings > Automatic Backups...** makes one [every day or week](#automatic-backups). All of
it is in the desktop app only.

| Part | What it is |
| --- | --- |
| Settings | Preferences, shortcuts, macros, themes, languages, profiles, scripts, agent chats, channels |
| Sessions, unsaved text and notes | The windows and their tabs, unsaved text, documents closed without saving, terminals of the last session, and the notes in the settings folder |
| Plugins and extensions | Notepad++ plugins of the settings folder, NotepadEX plugins, Zed extensions, and their settings |
| Passwords and API keys | API keys of AI models, and the saved passwords and tokens of databases, github.com, gitlab.com, Jupyter and MCP servers |

## What is not in it

- Your own files. The sessions only name them. A path in your home folder is changed to the home folder of
  the new computer, so copy the files to the same place there before you restart.
- All unsaved changes when the session snapshot is off in Preferences > Backup. The window lists such documents.
  Unsaved changes to password-protected documents are in the backup, encrypted with their own password too.
- Unsaved changes of huge files are in it, but they only fit the same file at the same path. If the file is not
  there after the move they are kept until it is. If it is another version, what you typed opens as a document
  of its own.
- The link of Cloud Sync, trusted folders, permissions of extensions, and tools found on the computer.
- Downloads: language servers, debug adapters, speech, OCR and built-in AI models, the indexes of Search by Meaning and Find in Files.
- Tokens of GitHub Enterprise and self-hosted GitLab servers.
- Notepad++ plugins, when a Windows backup is restored on another system.
- In a settings folder you chose (`-settingsDir`, Settings on cloud): files NotepadEX doesn't know.

- Other `.nexbackup` files, and the settings of automatic backups.

## Automatic backups

**Settings > Automatic Backups...** makes a backup every day or every week, to a folder you choose, and keeps
the last 5 (or 1 to 100). It is off until you set it up. The first one is made as soon as you press Save.

- **When:** a minute after the start at the earliest, once the last one is a day or a week old. If NotepadEX
  isn't running then, it is made after the next start. **Back Up Now** makes one in between.
- **While you work:** it runs in the background, and other work goes first. It has what is on the disk at that
  moment, so what you typed in the last seconds may only be in the next one.
- **What is deleted:** only backups that were made this way, in the folder that is set now, and only after a
  newer one was written and read back. For a moment the folder needs room for one more.
- **If it fails**, for example because the drive isn't connected, NotepadEX tries again every hour. After the
  second time it tells you, once until you start it again. A folder that is missing is never created.
- **With several windows** one of them makes the backup. With a [master password](RECOVERY.md#master-password)
  that wasn't entered there is none.

NotepadEX does not store the password. It stores what the password was made into for these backups, which
opens them, but doesn't tell the password: encrypted with the key in the system's credential store, or with the
master password. Without either it is in a file of the `keys` folder that only you can read. All backups made
until you change the password share the scrypt part of their header; each is encrypted with a key of its own.

Choose a folder on another drive, or one that is synced to the cloud. Several computers can use the same
folder: each deletes only its own backups.

## Restoring

The backup is unpacked and checked while you go on working. It is put in place at the next start, before
anything is read, once no other NotepadEX window is open.

- **Settings** are replaced, and files that are not in the backup stay. What was replaced is in
  `before-restore/<time>` in the settings folder. NotepadEX never deletes that folder.
- **Sessions** are added. If one was already there and has changed since, both are kept.
- **Plugins and extensions** replace those of the same name.
- **Passwords** go to the credential store right away, not at the next start.

Restore only backups you made. They bring scripts, plugins and Run commands, which run on your computer.

## The file

It is a gzipped tar archive in the [age](https://age-encryption.org) format with a password (scrypt), so it
opens without NotepadEX too:

```sh
age -d NotepadEX.nexbackup | tar -xz
```

- `backup.json` (first): the version, the computer, the parts, and the folders of the old computer.
- `settings/`, `local/`, `extensions/`: the files as they are on the disk. Unsaved text stays encrypted with
  its own key ([RECOVERY.md](RECOVERY.md#encryption)).
- `keys.json` (last): those keys, and the passwords of the credential store. The new computer keeps the keys
  under the same ids, beside its own.

After writing a backup, NotepadEX reads all of it back before it replaces an older file of that name.

`crates/notepadex/src/backup` has the code. A new file in the settings folder is in the backup by itself,
unless `NOT_CARRIED` names it. One that is of the computer, not of the user, belongs there; one in
`local_config_dir()` belongs in `LOCAL`.
