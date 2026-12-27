# Collaborate: editing a document together

Several people can edit the same open documents at once and see each other's carets and selections. One of them shares; the others connect straight to that person's NotepadEX. There is no account. When people cannot connect directly, a [relay](#a-relay) in between helps, which cannot read what it passes on.

It is in the desktop app for Windows, macOS and Linux, under **File > Collaborate** (and in the command palette). The web app can join a session that uses a relay, shared folders, voice calls and screens included, and [start one](#sharing-from-the-web-app) itself: a browser page cannot listen for others or connect to them directly.

## Sharing

1. Open the document and choose **File > Collaborate > Share This Document…**.
2. Check the name the others will see, whether they can edit or only watch, whether people on the internet may join, and how long invitations last, then press **Share**.
3. Press **Copy Invitation** and send the line that starts with `notepadex-share:` to the others, by chat or mail.
4. When somebody comes with it, NotepadEX asks you. Press **Let In** or **Decline**.

### Letting people in

Nobody gets into a session before you let them in. Until then they see that they are waiting, and get nothing: no text, no names of files or people.

- The name in the question is what the other person typed. If you do not expect them, ask them another way, or decline.
- Somebody who loses the connection for less than three minutes comes back without a question. After that, or after leaving, you are asked again.
- A question that nobody answers ends after ten minutes. Up to eight people can wait at once.
- An older version of NotepadEX says "Joining the session…" while it waits.

An invitation expires: after one hour, or after the 15 minutes, 8 hours or 1 day chosen under **Invitations expire after**. The time starts anew whenever you press **Copy Invitation**, and the Collaborate window says how much is left. Once it has expired, **Copy Invitation** makes a new one. **New Invitation** makes one at once, and those sent before let nobody in any more, for example when somebody you declined keeps asking. Those who are in the session stay in all these cases.

A session that is shown to a [channel](#channels) asks you as well, and the channel always has an invitation that works.

### In the session

**Share This Document…** on another document adds it to the same session. The Collaborate window (also a click on the names in the status bar) lists the people and the documents, stops sharing a document, removes somebody and ends the session. After somebody is removed, invitations sent before no longer work for anybody new; copy a new one.

Closing a shared document stops sharing it. Password-protected documents, pictures and PDF files cannot be shared, nor can documents over 32 MB. When a document seems to hold a password or key, NotepadEX asks before it shares it. If you write or paste one into a shared document later, your changes wait until you take it out or press **Send Anyway**. The notes of a channel are watched in the same way. A terminal is not. Up to 32 people can be in a session.

## Sharing a project folder

**File > Collaborate > Share Project Folder…** shares a whole folder instead of single documents: choose one of the folders of Folder as Workspace, or another. In a session that is running already, the Collaborate window has **Share Folder**. One folder can be shared at a time, next to any documents.

The others get the **Shared Project** panel. In it they can:

- **browse** the files as a tree, filter them by name, and see who is in which file,
- **open** a file with a click. It opens for the one who clicked, in your NotepadEX it opens in a tab behind the one you are in, and everybody who has it open edits it together. A tab that was opened only for others closes again once nobody has it open and it has no unsaved changes,
- **search** in the text of all files, with match case, whole word and regular expressions. Unsaved changes are searched too. The first 1000 lines are shown,
- **save** with File > Save (Ctrl+S), which writes the file in your folder. File > Save As makes a copy on their own computer,
- **create, rename and delete** files and folders, with **New File** and **New Folder** above the tree, a right click on a file or folder, or F2 and Delete.

Those who only watch can browse, open and search, but not save or change anything.

What is renamed stays open for everybody under its new name. What is deleted goes to the trash of your computer, and you are told who created, renamed or deleted what. The others can only change what they see: they cannot delete or rename a folder that has files in it which are hidden from them, make a file that would be hidden, or write over a file that is there. Something with unsaved changes cannot be deleted until it is saved.

They can go along with you, too: the file you have in front is shared as soon as it is one of the folder's.

What they do not see, and cannot open or search either:

- hidden files and folders (names that start with a dot, such as `.env` and `.git`),
- files that `.gitignore` names, and the folders `node_modules`, `bower_components`, `site-packages` and `__pycache__`,
- files that usually hold keys or passwords, such as `*.pem`, `*.key`, `*.env`, `*.kdbx`, `id_rsa`, `credentials.json` and `secrets.yaml`,
- links, and anything else outside of the folder.

A file in which NotepadEX finds a password or key opens for the others only after you agree: they are told to try again, and you are asked. Their searches show `*` in the place of such secrets. Not every secret can be recognised, so look through the folder before you share it. The list holds up to 20,000 files and follows new and deleted files within a few seconds. Files that are not text, or are over 32 MB, are listed but cannot be opened.

**Stop Sharing Folder** in the Collaborate window ends it; what the others have open stays with them as unsaved documents.

Both sides need a version of NotepadEX that has this. An older one can still join the session, and gets only the documents shared by themselves.

## Sharing a terminal

The person who shares can show the others a terminal. It is off until you turn it on, in each session anew:

1. Choose **File > Collaborate > Share Terminal…**, or go to **Terminal** in the Collaborate window.
2. Leave **The others can type in it** off to let them watch, or tick it to let them type.
3. Leave **Limit it to what I share** ticked, and enter the sites it may connect to, if any. See [Limits](#limits-of-a-shared-terminal).
4. Press **Share Terminal**. A new shell starts in your Terminal panel, in the shared folder if there is one. Your other terminals are not shown to anybody.

The others see it in the **Shared Terminal** panel, in the web app too. The status bar says that a terminal is shared, and the button above it names who is typing.

Letting others type lets them run commands on your computer. In a limited terminal those reach the shared folder and the sites you allowed. **Without the limit they run as you** and reach all your files and accounts: do that only with people you would let sit at your keyboard. Those who may only watch the session can never type.

To take it back, press **Stop Sharing** above the terminal, or choose **File > Collaborate > Stop Sharing Terminal**. The others see nothing more and can type nothing from that moment. Unticking the box stops the typing only. The shell stays open for you, and programs that somebody started in it keep running until you end them. The next terminal you share is for watching again until you tick the box, and limited again. **Stop Sharing Folder** also takes back a terminal that is limited to that folder.

### Limits of a shared terminal

A limited terminal is kept to this by the operating system, with all that is started in it:

- **Files:** of yours, it opens only the shared folder, but all of that: hidden files too, and files with passwords, about which NotepadEX asks before it shares them as documents. The system and installed programs can be read. The rest of your home folder, the repository around the shared folder, the settings and caches of your tools, and temporary files are closed. The terminal has an empty home folder of its own for those, so Git does not know your name there. Without a shared folder it starts in that home folder and opens none of your files.
- **Sites:** it connects only to the sites in the list under **It may connect to**, one on each line. When it tries another, a notice names the site, and **Allow** lets it through from then on. You can change the list while the terminal is shared. It is kept for the folder on this computer, apart from the sites of the project's own code. **Any site** lifts this limit, for your network and programs on this computer too.
- **Programs on this computer**, such as a database, count as a site: allow `localhost:5432`, for example. Only programs that use a proxy reach it.
- Variables that look like keys or hold an address with a password are taken out. Your startup files and history are not used, and `sudo` and SSH keys do not work.

**Limited** above the terminal shows that it is on. The limit cannot be changed while a terminal is shared, except for its sites. What to know:

- **Linux:** needs Linux 5.13 or later on an x64 or ARM64 processor, and for the sites Linux 6.7 or a system with unprivileged user namespaces. Sockets that are files are closed, so Docker, `tmux` and programs that talk that way do not work in it. A server started in it cannot be opened in your browser, unless you chose Any site.
- **macOS:** the clipboard and the keychain are closed too. Programs in the terminal cannot connect to each other over the network, unless you chose Any site.
- **Windows:** needs the Windows user of **File > Program Access**; the window offers to set it up. Programs on this computer stay reachable, and the caches of your tools can be changed.
- **Servers, WSL and dev containers:** a shared folder there is limited in the same way, by the system there.
- If it cannot be limited, it is not shared, and the window says why. That is so too when the shared folder holds your home folder.

The others can change every file in the shared folder. What they leave there, such as a build script or a Git hook, runs without limits when you run it later.

One terminal can be shared at a time. Everything that is shown in it goes to the others, passwords printed by a program included. When a program writes very much at once, they get the screen as it is a moment later instead of every line.

## Sharing from the web app

The web app can start a session with the documents you have open, or with a project folder. Choose **File > Collaborate > Share This Document…** or **Share Project Folder…** and enter the address of your [relay](#a-relay), which it needs. Others join with the desktop app or the web app.

The session lives in the page: it ends when you close or reload it, so keep it open. It cannot share a terminal, as it has none.

A folder can be shared from browsers that open folders. The same files are left out as on the desktop, and the others can do the same with it, with these differences:

- Keep the page in sight, for example in a window of its own. Browsers stop drawing a page that is hidden, and what the others ask of the folder is answered when it is back. Shared text, voices and screens go on.
- You are asked before something is deleted, because browsers have no recycle bin: it would be gone for good.
- Browsers do not tell when files change. NotepadEX looks again bit by bit, so a new file shows after some seconds, in a large folder later.
- Files over 2 MB are not searched.
- Firefox and Safari can only read folders. What the others save there is not written to the disk.

## Joining

Choose **File > Collaborate > Join Session…**, paste the invitation and press **Join**. The person who shares is asked whether to let you in; then the shared documents open in tabs. They are in no file on your computer: save one to keep a copy. A shared document you close can be opened again from the Collaborate window while the session lasts, and when the session ends the open ones stay as your own unsaved documents.

## Together

- Everybody has a colour. The name stands at a caret for a moment after it moves, and when the mouse is over it.
- **Go To** shows where somebody is, and **Follow** keeps showing it until you move your own caret.
- Undo and Redo take back and repeat your own changes only.
- What others write above the lines you see does not move your text.
- When a connection drops, both sides can go on editing. NotepadEX tries to reconnect for about three minutes, and then both get what they missed. After that the session is over for the one who was cut off, whose text stays as an unsaved document.

## Voice calls

Everybody in a session or a [channel](#channels) can talk. Press **Start Call** in the Collaborate or the Channels window, or choose **File > Collaborate > Join or Leave Voice Call**. The others see that a call is on and press **Join Call** when they want to; nobody is put into a call.

- **Mute** closes your microphone; the system no longer shows it as in use. **Sound Off** silences everybody for you and closes your microphone too. **Silence**, in the Channels window, silences one person.
- A green dot fills while somebody speaks. The status bar shows a telephone while you are in a call.
- **Microphone and loudspeakers** chooses the devices. A device that is unplugged is tried again every few seconds.
- The echo of your loudspeakers and steady noise around you are taken out before anything is sent, and quiet voices are raised.
- A call takes about 5 KB a second for each person who speaks, and next to nothing in silence.

The voices go the same way as the edits: through the computer of the person who shares, or through your relay, and always encrypted. Every person in the call must have a version of NotepadEX with calls. On Linux, calls use PulseAudio, PipeWire or ALSA through `pacat`, `pw-play` or `aplay`. In the web app the browser has the microphone: it asks once whether the page may use it, and takes out the echo and the noise itself.

## Screen sharing

Everybody in a session or a [channel](#channels) can show the others a screen, those who may only watch included. Press **Share Screen…** in the Collaborate or the Channels window, or choose it under **File > Collaborate**, pick the screen and press **Share Screen**. The others see "shows a screen" below the name and press **Watch**; nobody has to look. The screen opens in a window, as **Fit to Window** or in **Actual Size**.

- Whoever watches sees everything on that screen: messages that pop up, and other windows. NotepadEX hides the passwords and keys it finds in its own windows meanwhile, as **View > Hide Passwords and Keys** does, but it can miss one. The status bar says that your screen is shown, and the window whether somebody looks at it.
- **Stop Sharing Screen** ends it, and so does leaving the session or the channel.
- Up to four screens can be shown at once. Each person watches one at a time.
- In the web app the browser asks what to show, and also offers a single window or tab. The desktop app shows whole screens.
- No pictures are taken while nobody looks. While somebody does, only what changed is sent, about ten times a second. Text stays exact. Photos and films are sent roughly while they move and once more, well, when they stand still. It is made for code and documents, not for watching films, and there is no sound.
- A slow connection skips pictures instead of falling behind, and voices and edits go first.
- Screens larger than about four million pixels (2560 × 1600) are made smaller.

What it needs:

- **Windows** needs nothing.
- **macOS** asks once whether NotepadEX may record the screen (System Settings > Privacy & Security > Screen & System Audio Recording). Start NotepadEX again after that.
- **Linux with X11** needs nothing. **With Wayland** the desktop asks which screen to show, and `gst-launch-1.0` with the PipeWire plugin of GStreamer has to be installed (`gstreamer1.0-tools` and `gstreamer1.0-pipewire` in Debian and Ubuntu).
- **Web app:** a browser on a computer. Browsers on phones and tablets do not let pages show the screen, but they can watch.

The one who shares the session, or whose computer has the channel, must have a version with screen sharing.

## Channels

A session ends when the person who shares it stops. A channel stays: it is a place where the same people meet again, to talk, to write notes together and to show each other what they work on. No server keeps it. Whoever comes first opens it, and when that person leaves, somebody else who is there takes over by themselves.

1. Choose **File > Collaborate > Channels…**, give the channel a name and press **Create Channel**. Enter a [relay](#a-relay) when the members are not all on one network or VPN; it cannot be added later.
2. Press **Copy Invitation** and send the line that starts with `notepadex-channel:` to the others.
3. They paste it under "Add a channel you were invited to" and wait. Everybody in the channel is asked: press **Let In** or **Decline**. The first answer counts.
4. From then on they are a member. The channel is in their list, and **Enter** goes into it without a question, whoever is there.

In a channel:

- **Notes** are a document that everybody in the channel can write in. Every member keeps a copy, so they are there whoever comes first. Notes that were written apart are merged when the members meet; where two changed the same line, both versions stay.
- **Share "…" Here** shares the current document and shows it to the channel, where the others press **Join**. "Show what I share to this channel" does so with a session you already have.
- **More > Enter When NotepadEX Starts** goes in by itself.
- **Not here now** lists the members who are away.
- The person who made the channel can **Remove** a member, there or away, for good. The others stay members, those who are away too. Somebody who was removed can only come back with a new invitation, and when they are let in again.

### Who gets into a channel

- An invitation only lets somebody ask. It expires after the time chosen under **Invitations expire after**, the same as for sessions, which starts anew with **Copy Invitation**. **Take Them Back** ends all invitations at once, and so does removing somebody. The members stay in all these cases.
- Until they are let in, they get nothing: no notes, and no names of people. When nobody is in the channel, NotepadEX tries again every few seconds.
- The name in the question is what the other person typed. Next to it is a code of six digits, which their NotepadEX shows as well. Ask them for it, by phone for example, to be sure who it is.
- Every member can invite somebody and let them in, not only the one who made the channel.
- A question that nobody answers ends after ten minutes. Up to eight people can wait at once.

A channel made with an earlier version goes on as it was: everybody who has its invitation can come in, and nobody is asked. The person who made it can change that with **Ask Before Anybody Joins…**. The others need this version of NotepadEX and a new invitation then. The notes stay.

You are in one channel at a time, and can be in a session besides. Without a relay, the members look for each other at the addresses in the invitation and at those where they met before. The web app has no channels.

## Who can connect

The person who shares must be reachable for the others:

- **On the same network, or in the same VPN** (Tailscale, WireGuard, a company VPN), it works as it is. Windows and macOS may ask once whether NotepadEX may accept connections: allow it.
- **Over the internet**, tick "Let people on the internet join". NotepadEX then asks the router to open a port (UPnP) and closes it when the session ends. The window says whether it worked. It does not when the router has UPnP turned off, or when the internet provider shares one address between customers. Then use a relay, a VPN such as Tailscale, or let somebody else share.
- **Through a relay**, from anywhere, and with the web app: see below.

## A relay

A relay is a small server that both sides connect to, so no router has to let anybody in. Tick "Let people on the internet join" and enter its address under "Relay", for example `wss://relay.example.com`. The invitation then names it, and the others need to set nothing. NotepadEX remembers the address.

- The relay is the second choice: whoever can connect directly does. Only when that has not worked for two seconds is the relay tried.
- The web app always goes through the relay, to join and to share.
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

- An invitation holds the addresses of the computer that shares and a random 128-bit secret made for the session. Whoever has it can ask to join until it expires, so send it only to people you trust. The computer that shares checks both, that the invitation has not expired and that somebody was let in, and sends nothing of the session before.
- Connections use the Noise protocol (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`) with that secret: nobody without the invitation can connect, read along or change anything, or even ask to be let in.
- That holds for a relay, too: the encryption is between the participants, and the secret never goes to the relay. It sees the internet addresses of those who connect, when, and how much they send. It could cut a connection, but not read or change what is sent. It keeps no log.
- Voices and screens are encrypted like everything else. The computer of the person who shares passes them on and could listen in, as it takes part in the session anyway; a relay cannot. Nothing is recorded.
- Each member of a channel has a key pair of their own (Ed25519), made on their computer for that channel alone. A member is somebody whose key was signed by the one who made the channel, or by another member. On each connection both sides sign what only this connection has, so knowing the secret of the channel is not enough to come in, or to pass for the one who has it open.
- Only the one who made the channel can sign that somebody is removed. The channel gets a new secret then, which the removed person never gets. No server tells the members: somebody who was away learns it when they next meet a member who knows. Until then, they could meet the removed person and take them for a member.
- Whoever makes the channel and loses their computer cannot remove anybody any more; make a new channel then.
- In a channel made with an earlier version, the invitation is the key to it for good: everybody who has it can come in at any time, and nobody is asked, until the one who made it changes that.
- The keys of your channels and your copy of the notes are in `channels.sealed` in the configuration folder, encrypted with a key in the system's credential store. Without a credential store, with a folder chosen with `-settingsDir`, and with the settings in a cloud folder (Preferences > Cloud & Link), which other computers read too, they are in `channels.json`, not encrypted.
- "Only watch" is enforced by the computer that shares.
- So is what a shared folder gives away: every file that somebody asks for is looked up in the list made there, and links are checked again when it is opened. Whoever can edit can change the files of the folder, also those that you run later, such as build scripts: share it only with people you trust, or let them only watch.
- Creating, renaming and deleting go by the same list, and names that lead out of the folder are refused.
- What somebody types in a shared terminal is passed on only while the person who shares has a terminal shared, lets others type in it, and lets that person edit. The computer that shares checks this for every key. Unless that person turned it off, the system keeps the shell to the shared folder and to the sites they allowed ([Limits](#limits-of-a-shared-terminal)); a shell that cannot be kept to them does not start.
- Somebody who joins gets the shared text as it was when it was shared and every edit since, so text deleted during the session does reach them. What was deleted before does not.

## How it works

Every participant holds each shared document as a CRDT, the `text::Buffer` of the zedex editing core, so edits made at the same moment end up the same everywhere without locks. The crate `nex-collab` has the shared documents (`shared.rs`), the hub in the app of the person who shares (`hub.rs`, with `hub/native.rs` and `hub/web.rs` for the desktop and the web app), the shared folder (`project.rs`, with `project/disk.rs` and `project/page.rs`), the shared screens (`hub/screens.rs`, and `pace.rs` for how much may be on its way), the encrypted connections (`secure.rs`), the way through a relay (`relay.rs`, and `relay_web.rs` in the web app), the messages (`wire.rs`), the channels (`channel.rs`) and who belongs to them (`members.rs`). The crate `nex-voice` has the calls: Opus at 16 kHz in packets of 20 ms, with the echo cancelling and noise suppression of WebRTC, both in Rust; in the web app the browser does the latter, and `call.js` plays and listens beside the page. The crate `nex-screen` takes pictures of a screen and cuts them into squares of 128 pixels, of which only those that changed are sent: packed without loss when they have few colours, as text does, else as JPEG. There is no video codec in it. `crates/notepadex/src/collab.rs` ties it to the tabs and the window, `collab/folder.rs` answers what the others ask of the folder, `collab/panel.rs` is the Shared Project panel, `collab/terminal.rs` the shared terminal, `collab/call.rs` the calls, and `collab/screen.rs` the screens.

`NOTEPADEX_COLLAB_SHARE=file` shares the document opened at the start and writes the invitation to `file`, and with `NOTEPADEX_COLLAB_FOLDER=folder` shares that folder instead; `NOTEPADEX_COLLAB_JOIN=file` joins with it, once it is let in in the window of the one who shares. Together with `NOTEPADEX_CONFIG_DIR` they run several people on one computer, for tests.
