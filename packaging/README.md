# Packaging

Where the NotepadEX icon comes from on each platform.

| Platform | Icon | Made by |
| --- | --- | --- |
| Windows, `notepadex.exe` | `docs/brand/logo/notepadex.ico`, embedded as icon 1 with the version information | `crates/notepadex/build.rs` |
| Windows installer | the same `.ico`: shortcuts, Apps & features, file associations | `installer/NotepadEX.wxs` |
| Linux | `docs/brand/png/icon-*.png` and `logo/mark.svg` in the hicolor theme, `notepadex.desktop` | `linux/install.sh` |
| macOS | `macos/NotepadEX.icns`, from `docs/brand/png/app-icon-1024.png` | `macos/make-app.sh` |
| Every desktop, the window | the `.ico` (the app tile on macOS), set at start | `crates/notepadex/src/main.rs` |
| Web app | favicon and manifest icons | `website/` |
