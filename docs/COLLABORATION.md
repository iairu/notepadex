# Collaborate: editing a document together

Several people can edit the same open documents at once and see each other's carets and selections. One of them shares; the others connect straight to that person's NotepadEX. There is no account. When people cannot connect directly, a [relay](#a-relay) in between helps, which cannot read what it passes on.

It is in the desktop app for Windows, macOS and Linux, under **File > Collaborate** (and in the command palette). The web app can join a session that uses a relay, shared folders included, but not share: a browser page cannot listen for others or connect to them directly.

## Sharing

1. Open the document and choose **File > Collaborate > Share This Document…**.
2. Check the name the others will see, whether they can edit or only watch, and whether people on the internet may join, then press **Share**.
3. Press **Copy Invitation** and send the line that starts with `notepadex-share:` to the others, by chat or mail.

**Share This Document…** on another document adds it to the same session. The Collaborate window (also a click on the names in the status bar) lists the people and the documents, stops sharing a document, removes somebody and ends the session. After somebody is removed, invitations sent before no longer work for anybody new; copy a new one.

Closing a shared document stops sharing it. Password-protected documents, pictures and PDF files cannot be shared, nor can documents over 32 MB. Up to 32 people can be in a session.

## Sharing a project folder

**File > Collaborate > Share Project Folder…** shares a whole folder instead of single documents: choose one of the folders of Folder as Workspace, or another. In a session that is running already, the Collaborate window has **Share Folder**. One folder can be shared at a time, next to any documents.

The others get the **Shared Project** panel. In it they can:

- **browse** the files as a tree, filter them by name, and see who is in which file,
- **open** a file with a click. It opens for the one who clicked, in your NotepadEX it opens in a tab behind the one you are in, and everybody who has it open edits it together. A tab that was opened only for others closes again once nobody has it open and it has no unsaved changes,
- **search** in the text of all files, with match case, whole word and regular expressions. Unsaved changes are searched too. The first 1000 lines are shown,
- **save** with File > Save (Ctrl+S), which writes the file in your folder. File > Save As makes a copy on their own computer.

They can go along with you, too: the file you have in front is shared as soon as it is one of the folder's.

What they do not see, and cannot open or search either:

- hidden files and folders (names that start with a dot, such as `.env` and `.git`),
- files that `.gitignore` names, and the folders `node_modules`, `bower_components`, `site-packages` and `__pycache__`,
- files that usually hold keys or passwords, such as `*.pem`, `*.key`, `*.env`, `*.kdbx`, `id_rsa`, `credentials.json` and `secrets.yaml`,
- links, and anything else outside of the folder.

A password written into an ordinary file is seen, so look through the folder before you share it. The list holds up to 20,000 files and follows new and deleted files within a few seconds. Files that are not text, or are over 32 MB, are listed but cannot be opened. The others cannot create, rename or delete files, or run anything.

**Stop Sharing Folder** in the Collaborate window ends it; what the others have open stays with them as unsaved documents.

Both sides need a version of NotepadEX that has this. An older one can still join the session, and gets only the documents shared by themselves.

## Joining

Choose **File > Collaborate > Join Session…**, paste the invitation and press **Join**. The shared documents open in tabs. They are in no file on your computer: save one to keep a copy. A shared document you close can be opened again from the Collaborate window while the session lasts, and when the session ends the open ones stay as your own unsaved documents.

## Together

- Everybody has a colour. The name stands at a caret for a moment after it moves, and when the mouse is over it.
- **Go To** shows where somebody is, and **Follow** keeps showing it until you move your own caret.
- Undo and Redo take back and repeat your own changes only.
- What others write above the lines you see does not move your text.
- When a connection drops, both sides can go on editing. NotepadEX tries to reconnect for about three minutes, and then both get what they missed. After that the session is over for the one who was cut off, whose text stays as an unsaved document.

## Who can connect

The person who shares must be reachable for the others:

- **On the same network, or in the same VPN** (Tailscale, WireGuard, a company VPN), it works as it is. Windows and macOS may ask once whether NotepadEX may accept connections: allow it.
- **Over the internet**, tick "Let people on the internet join". NotepadEX then asks the router to open a port (UPnP) and closes it when the session ends. The window says whether it worked. It does not when the router has UPnP turned off, or when the internet provider shares one address between customers. Then use a relay, a VPN such as Tailscale, or let somebody else share.
- **Through a relay**, from anywhere, and with the web app: see below.

## A relay

A relay is a small server that both sides connect to, so no router has to let anybody in. Tick "Let people on the internet join" and enter its address under "Relay", for example `wss://relay.example.com`. The invitation then names it, and the others need to set nothing. NotepadEX remembers the address.

- The relay is the second choice: whoever can connect directly does. Only when that has not worked for two seconds is the relay tried.
- The web app always goes through the relay.
- The Collaborate window tells whether the relay can be used, and somebody who joined through it sees that there.
- When the relay is gone for a while, both sides go on editing and exchange what they missed once it is back, as with any lost connection.
- An invitation with a relay needs this version of NotepadEX or a later one. Invitations without one can still be used by older versions; the one who shares must have a version at least as new as those who join.

### Running a relay

There is no public relay yet, so you run your own: the crate `nex-relay`, one program without files, database or configuration.

```
cargo build --release -p nex-relay
target/release/nex-relay --listen 127.0.0.1:47832
```

Or as a container: `docker build -t nex-relay crates/nex-relay`, then `docker run -p 127.0.0.1:47832:47832 nex-relay`. It listens on the port in the environment variable `PORT` when there is one, as hosting services expect.

It speaks plain HTTP and WebSockets, and browsers only connect with HTTPS, so put a proxy with a certificate in front. With [Caddy](https://caddyserver.com) that is the whole configuration:

```
relay.example.com {
    reverse_proxy 127.0.0.1:47832
}
```

Start the relay with `--address-header X-Forwarded-For` then: it allows 100 connections from one address, and without that option everybody behind the proxy counts as one. Use the option only behind a proxy that sets the header. Other limits: 1000 sessions, 4000 connections, 40 guests in a session, 4 MB a second for each direction of a connection.

Run one instance only. The two sides of a session have to meet in the same process, so services that start several copies or stop them after a few minutes do not fit.

To offer a relay to everybody, set the repository variable `NOTEPADEX_RELAY` (Settings > Secrets and variables > Actions > Variables) to its address: the builds made after that have it filled in.

## Security

- An invitation holds the addresses of the computer that shares and a random 128-bit secret made for the session. Whoever has it can join, so send it only to people you trust.
- Connections use the Noise protocol (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`) with that secret: nobody without the invitation can connect, read along or change anything.
- That holds for a relay, too: the encryption is between the participants, and the secret never goes to the relay. It sees the internet addresses of those who connect, when, and how much they send. It could cut a connection, but not read or change what is sent. It keeps no log.
- "Only watch" is enforced by the computer that shares.
- So is what a shared folder gives away: every file that somebody asks for is looked up in the list made there, and links are checked again when it is opened. Whoever can edit can change the files of the folder, also those that you run later, such as build scripts: share it only with people you trust, or let them only watch.
- Somebody who joins gets the shared text as it was when it was shared and every edit since, so text deleted during the session does reach them. What was deleted before does not.

## How it works

Every participant holds each shared document as a CRDT, the `text::Buffer` of the zedex editing core, so edits made at the same moment end up the same everywhere without locks. The crate `nex-collab` has the shared documents (`shared.rs`), the hub in the app of the person who shares (`hub.rs`), the shared folder (`project.rs`), the encrypted connections (`secure.rs`), the way through a relay (`relay.rs`, and `relay_web.rs` in the web app) and the messages (`wire.rs`). `crates/notepadex/src/collab.rs` ties it to the tabs and the window, `collab/folder.rs` answers what the others ask of the folder, and `collab/panel.rs` is the Shared Project panel.

`NOTEPADEX_COLLAB_SHARE=file` shares the document opened at the start and writes the invitation to `file`, and with `NOTEPADEX_COLLAB_FOLDER=folder` shares that folder instead; `NOTEPADEX_COLLAB_JOIN=file` joins with it. Together with `NOTEPADEX_CONFIG_DIR` they run several people on one computer, for tests.
