# The pictures of the documentation

The pictures in `../static/docs-img/` are taken from the real program. Each
`*.scene` file here starts NotepadEX without a window, plays a few steps and
takes pictures, so all of them can be taken again when the look changes.

```sh
python3 website/shots/take.py                      # every scene, into static/docs-img
python3 website/shots/take.py git --out /tmp/look  # one scene, into another folder
node website/shots/web.cjs [folder] [address]      # the web app, from the live site
```

`take.py` builds the test program of the crate `notepadex` and runs its
ignored test `uitest::docs::pictures` once for each scene. `--program` takes
one that is built already, and `--show` prints what the scenes wrote. The
folder in `--home` shows in title bars, so give it a short name. The version in
the pictures is the one in `Cargo.toml`: stamp it first with
`.github/scripts/stamp-version.sh`, and undo that before you commit.

It needs Linux with git, Node, Pillow, and for some scenes the Python
packages `debugpy`, `reportlab` and `matplotlib`, the language servers `gopls` and
`rust-analyzer`, and the internet for the Zed extensions. Services such as
GitHub and the AI models are played by the small servers in `files/`; no scene
signs in anywhere. `web.cjs` and the scene `publish` need Playwright.

Four pictures are not made here: `installer-wizard.webp` needs Windows,
`dictation.webp` and `voice-call.webp` need a microphone, and
`dev-container.webp` needs Docker.
Do not add pictures of your own desktop: they show folders, programs and
documents that are nobody else's business.

The scenes `readme` and `tour` take the pictures of the README of the
repository, on dark and on light. A picture named `readme-log-dark` goes to
`docs/images/log-dark.webp`. The scene `home` takes the two of the home page: a
picture named `home-git` goes to `../static/shots/git-1100.webp`, `git-2200.webp`
and `git-1100.png`.

## A scene

One step on each line. Words with spaces go in quotes. `$SHOTS_DIR` is this
folder, and the working folder is the scene's own home, empty at the start.

| Step | What it does |
| --- | --- |
| `sh cp -r $SHOTS_DIR/files/notes .` | Runs a shell command |
| `env NAME value` | Sets an environment variable |
| `open dark 1100x700 a.rs -n15` | Starts NotepadEX in a window of that size, with files and command line switches |
| `scale 2` | Pixels of the pictures for each point, for the windows opened after it; 1.5 without it |
| `folder notes` | Opens a folder in the Explorer |
| `run IDM_VIEW_TAB_NEXT` | Runs a command by its name or number |
| `palette Monokai`, `find main` | Runs a command from the palette, or only opens the palette with that text |
| `click "Save*"` | Clicks what has that name; `Role:name` for one kind, such as `Button:Replace`, or a point `400,300` |
| `right-click`, `double-click`, `hover` | The same with the mouse in other ways |
| `wheel -300` | Scrolls under the pointer |
| `drag 10,10 200,40`, `hold …` | Drags through the points; `hold` leaves the button down |
| `key Ctrl+Home`, `hold-keys Ctrl+Tab` | Presses keys; `hold-keys` leaves Ctrl down |
| `type text\nmore\s` | Types; `\n` is Enter and `\s` a space |
| `caret "text"`, `select "from" "to"` | Puts the caret after a text, or selects from one text to the end of another |
| `tab 2` | Shows the second tab |
| `wait "Ready*"`, `gone "Loading*"` | Waits until something shows, or is gone |
| `sleep 0.5`, `frames 5` | Lets time or frames pass |
| `answer out.pdf` | Answers the next file dialog |
| `linked 1 notes shapes` | Shows Cloud Sync as linked, with that many documents and these synced folders, of which the first is on this device |
| `debug Debugpy 18093 {…}` | Starts a debug session at a running adapter; `$PWD` in it is the scene's home |
| `sessions` | Shows the sessions of other devices |
| `swap` | Goes to a second NotepadEX, for two people who work together, and back |
| `dump` | Writes the names and places of everything on the screen to the log |
| `shot name`, `shot name 0,0 600,400` | Takes a picture, or a part of the window |
