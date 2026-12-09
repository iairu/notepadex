<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo/lockup-on-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/brand/logo/lockup-on-light.svg">
    <img alt="NotepadEX" src="docs/brand/logo/lockup-on-light.svg" height="72">
  </picture>
</h1>

<p align="center"><strong>Notepad++, rebuilt in Rust and made to be extended.</strong></p>

<p align="center">
  A faithful Rust port of the Notepad++ source code editor: the same menus, the same dialogs, the same shortcuts.<br>
  Windows first, other platforms after that.
</p>

<p align="center">
  <a href="https://github.com/iairu/notepadex/actions/workflows/ci.yml"><img alt="Build" src="https://github.com/iairu/notepadex/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="https://github.com/iairu/notepadex/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/iairu/notepadex?include_prereleases&label=release&color=1a1a1a"></a>
  <img alt="Windows" src="https://img.shields.io/badge/platform-Windows-1a1a1a">
  <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-1a1a1a">
  <a href="https://github.com/iairu/notepadex/stargazers"><img alt="GitHub stars" src="https://img.shields.io/github/stars/iairu/notepadex?style=flat&logo=github&color=1a1a1a"></a>
  <a href="LICENSE"><img alt="GPL-3.0 license" src="https://img.shields.io/badge/license-GPL--3.0-1a1a1a"></a>
</p>

<p align="center">
  <a href="#project-status">Status</a> ·
  <a href="#download">Download</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="#roadmap">Roadmap</a> ·
  <a href="#contributing">Contributing</a> ·
  <a href="https://github.com/iairu/notepadex/issues">Report a problem</a>
</p>

NotepadEX is a ground-up rewrite of [Notepad++](https://notepad-plus-plus.org/) in Rust. The EX stands for *extensible* and *extended*: the first goal is an editor that a Notepad++ user cannot tell apart from the original, and the second is to build new features and new platforms on top of that.

## Project status

**NotepadEX is in early development and there is no usable release yet.** The port is being written now. This README describes where the project is going; it will list what works as each part lands.

## Goals

1. **Complete parity with Notepad++.** Every feature, every dialog and every menu entry, down to where each control sits in the Preferences window. If Notepad++ does it, NotepadEX does it the same way.
2. **Extended.** Once parity is reached, new features that Notepad++ does not have.
3. **Everywhere.** Windows is the first platform. Ports to other platforms follow.

## Download

Releases are on the [releases page](https://github.com/iairu/notepadex/releases). Each file has a `.sha256` beside it to check the download.

| Platform | File | How |
| --- | --- | --- |
| Windows | `NotepadEX-<version>-x64.msi` | The installer (not code-signed yet, so SmartScreen asks once: More info, Run anyway). |
| Windows, portable | `NotepadEX-<version>-x64.zip` | Unzip anywhere and run `notepadex.exe`. |
| macOS (Apple silicon and Intel) | `NotepadEX-<version>-macos-universal.dmg` or `.zip` | Drag NotepadEX to Applications. It is not notarized, so open it the first time with right-click, Open. |
| Linux (Debian, Ubuntu) | `notepadex_<version>_amd64.deb` | `sudo apt install ./notepadex_<version>_amd64.deb` |
| Linux, portable | `NotepadEX-<version>-linux-x64.tar.gz` | Unpack and run `./notepadex`, or `packaging/linux/install.sh` to add it to the menu. |
| Web | `NotepadEX-<version>-web.zip` | The web app as static files, to host yourself. |

## Build from source

You need [Rust](https://rustup.rs/) (the stable toolchain) on Windows 10 or later, with the MSVC build tools that `rustup` offers to install.

```sh
git clone https://github.com/iairu/notepadex
cd notepadex
cargo build --release
```

The program is written to `target/release/`. On Windows the NotepadEX icon is built into `notepadex.exe`. On Linux, `packaging/linux/install.sh` adds the launcher entry and icon; on macOS, `packaging/macos/make-app.sh` makes `NotepadEX.app` (see [packaging/README.md](packaging/README.md)).

To run the same checks as the build server before sending a change:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
```

## Roadmap

- [ ] Port all of Notepad++ to Rust: editor, menus, dialogs, Preferences, syntax highlighting, search, macros, plugins, localisation
- [ ] First Windows release
- [ ] New features beyond Notepad++
- [ ] Ports to other platforms

## Contributing

Problems and ideas are welcome in the [issue tracker](https://github.com/iairu/notepadex/issues). For a difference in behaviour from Notepad++, please say which Notepad++ version you compared against and what it does there.

Pull requests are checked automatically: formatting, Clippy with warnings as errors, the tests, and a Windows release build.

### Releasing

Releases are built by GitHub Actions, not by hand:

1. Set the new version in `Cargo.toml` and merge that to `main`.
2. Push a tag with the same version: `git tag v0.1.0 && git push origin v0.1.0`.

The [release workflow](.github/workflows/release.yml) runs the tests, checks that the tag matches `Cargo.toml`, builds and zips the Windows package, and publishes a GitHub release with generated notes. A tag with a hyphen, such as `v0.1.0-beta.1`, is published as a pre-release.

## Credits

NotepadEX is based on [Notepad++](https://github.com/notepad-plus-plus/notepad-plus-plus) by Don Ho and its contributors. Notepad++ is in turn built on [Scintilla](https://www.scintilla.org/) and Lexilla by Neil Hodgson.

Syntax highlighting uses [tree-sitter](https://tree-sitter.github.io/) and its grammars, with the highlight queries of [zedex](https://github.com/iairu/zedex) (from [Zed](https://zed.dev)) and, for a few languages, of [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter) (Apache-2.0); the colours are those of the Notepad++ Style Configurator themes.

NotepadEX is an independent project. It is not affiliated with or endorsed by the Notepad++ project, and "Notepad++" is the name of that project, used here only to say what NotepadEX is a port of.

## Star history

<a href="https://star-history.com/#iairu/notepadex&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date&theme=dark">
    <img alt="Star history chart for iairu/notepadex" src="https://api.star-history.com/svg?repos=iairu/notepadex&type=Date" width="640">
  </picture>
</a>

If NotepadEX is useful to you, a ⭐ helps other people find it.

## License

NotepadEX is free software under the [GNU General Public License, version 3](LICENSE), the same license as Notepad++, which it derives from.
