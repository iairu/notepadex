# Collaborate: editing a document together

Several people can edit the same open documents at once and see each other's carets and selections. One of them shares; the others connect straight to that person's NotepadEX. There is no account and no server to run.

It is in the desktop app for Windows, macOS and Linux, under **File > Collaborate** (and in the command palette). The web app does not have it: a browser page cannot listen for others or connect to them directly.

## Sharing

1. Open the document and choose **File > Collaborate > Share This Document…**.
2. Check the name the others will see, whether they can edit or only watch, and whether people on the internet may join, then press **Share**.
3. Press **Copy Invitation** and send the line that starts with `notepadex-share:` to the others, by chat or mail.

**Share This Document…** on another document adds it to the same session. The Collaborate window (also a click on the names in the status bar) lists the people and the documents, stops sharing a document, removes somebody and ends the session. After somebody is removed, invitations sent before no longer work for anybody new; copy a new one.

Closing a shared document stops sharing it. Password-protected documents, pictures and PDF files cannot be shared, nor can documents over 32 MB. Up to 32 people can be in a session.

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
- **Over the internet**, tick "Let people on the internet join". NotepadEX then asks the router to open a port (UPnP) and closes it when the session ends. The window says whether it worked. It does not when the router has UPnP turned off, or when the internet provider shares one address between customers. Then use a VPN such as Tailscale, or let somebody else share.

## Security

- An invitation holds the addresses of the computer that shares and a random 128-bit secret made for the session. Whoever has it can join, so send it only to people you trust.
- Connections use the Noise protocol (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`) with that secret: nobody without the invitation can connect, read along or change anything.
- "Only watch" is enforced by the computer that shares.
- Somebody who joins gets the shared text as it was when it was shared and every edit since, so text deleted during the session does reach them. What was deleted before does not.

## How it works

Every participant holds each shared document as a CRDT, the `text::Buffer` of the zedex editing core, so edits made at the same moment end up the same everywhere without locks. The crate `nex-collab` has the shared documents (`shared.rs`), the hub in the app of the person who shares (`hub.rs`), the encrypted connections (`secure.rs`) and the messages (`wire.rs`). `crates/notepadex/src/collab.rs` ties it to the tabs and the window.

`NOTEPADEX_COLLAB_SHARE=file` shares the document opened at the start and writes the invitation to `file`; `NOTEPADEX_COLLAB_JOIN=file` joins with it. Together with `NOTEPADEX_CONFIG_DIR` they run several people on one computer, for tests.
