# Packaging

Where the NotepadEX icon comes from on each platform.

| Platform | Icon | Made by |
| --- | --- | --- |
| Windows, `notepadex.exe` | `docs/brand/logo/notepadex.ico`, embedded as icon 1 with the version information | `crates/notepadex/build.rs` |
| Windows installer | the same `.ico`: shortcuts, Apps & features | `installer/NotepadEX.wxs` |
| Windows, files that open in NotepadEX | `docs/brand/logo/notepadex-file.ico`: a page with the NotepadEX mark in the corner | `DefaultIcon` of .txt in `installer/NotepadEX.wxs`, and of types without their own icon in Preferences > File Association |
| Windows, files of a type with its own icon (.md, .rs, .pdf, ...) | `docs/brand/file-icons/*.ico`, embedded in `notepadex.exe` as icons 101 and up | `docs/brand/file-icons/types.tsv`, through `crates/notepadex/build.rs`, `installer/FileTypes.wxs` and `file_type_icons.rs` |
| macOS, documents | `macos/NotepadEX-document.icns`, the same page icon | `CFBundleTypeIconFile` in `macos/Info.plist` |
| macOS, files of a type with its own icon | `macos/file-icons/*.icns` | the same |
| Linux | `docs/brand/png/icon-*.png` and `logo/mark.svg` in the hicolor theme, `notepadex.desktop` | `linux/install.sh`, and Settings > Add to Applications Menu... (`crates/notepadex/src/app_menu.rs`) |
| macOS | `macos/NotepadEX.icns`, from `docs/brand/png/app-icon-1024.png` | `macos/make-app.sh` |
| Every desktop, the window | the `.ico` (the app tile on macOS), set at start | `crates/notepadex/src/main.rs` |
| Web app | favicon and manifest icons | `website/` |

The document icon is made by `docs/brand/tools/file_icon.js` (the SVG, the
`.ico`, the `.icns` and `docs/brand/png/file-icon-*.png`). Linux shows the
icon theme's own icon for text files, by MIME type, so it has no document icon.

The icons of file types are made by `docs/brand/tools/file_type_icons.js` from
the list in `docs/brand/file-icons/types.tsv`. To add a type, add a line there
with the next free id and run the script: it also writes the types into
`installer/FileTypes.wxs` and `macos/Info.plist`.

Each install step also refreshes the icons the system has cached, so the
logo shows at once: the MSI runs `ie4uinit -show` at the end of an install,
upgrade or removal (and `associate.cmd` after it changes a default app),
`linux/install.sh` updates the hicolor icon cache and the desktop database,
and `macos/make-app.sh` touches the bundle and registers it again with
Launch Services.

Both `.icns` files are written by `macos/make-icns.py`, with the entries
Apple's `iconutil` writes and every picture 8-bit RGBA. Finder draws
palette or alpha-less PNG entries as noise at the small sizes it uses in
lists and the copy dialog, while the Dock, which draws the big ones, looks
right. The macOS release checks each `.icns` with `iconutil`, and the `.dmg`
shows the app icon as its volume icon.
